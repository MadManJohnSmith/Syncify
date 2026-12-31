<template>
  <section data-testid="migration-review-panel" class="mt-6 rounded-xl border border-warn/40 bg-warn/5 overflow-hidden">
    <div class="px-4 py-3 border-b border-warn/30 bg-surface/60">
      <div class="flex items-start justify-between gap-3">
        <div class="min-w-0 flex-1">
          <h3 class="text-sm font-semibold text-ink">Review doubtful matches</h3>
          <p class="text-xs text-ink-2 mt-0.5">
            Only items without a match or below the {{ Math.round(threshold * 100) }}% threshold enter review.
            Everything else migrates automatically. Accept a destination or skip the item; the next migration applies it.
          </p>
        </div>
        <span
          v-if="queue"
          data-testid="review-progress"
          class="text-xs text-ink-2 tabular-nums bg-elevated px-2.5 py-1 rounded-lg border border-line/70 shrink-0"
        >
          Scanned {{ queue.scanned }} of {{ queue.total.toLocaleString() }}
        </span>
      </div>
    </div>

    <div v-if="loading && !queue" data-testid="review-panel-loading" class="flex items-center gap-2 px-4 py-4 text-sm text-ink-2">
      <span class="material-symbols-outlined animate-spin text-accent text-[18px]">progress_activity</span>
      Looking for doubtful matches...
    </div>

    <div v-else-if="error && !queue" data-testid="review-panel-error" class="px-4 py-4">
      <p class="text-sm text-error">{{ error }}</p>
      <button
        type="button"
        data-testid="review-retry"
        class="mt-2 min-h-8 px-3 py-1 text-xs font-medium rounded-lg bg-accent text-on-accent hover:bg-accent-hover transition-colors"
        @click="reload"
      >
        Retry
      </button>
    </div>

    <div v-else-if="queue && queue.items.length === 0 && !queue.next_offset" data-testid="review-panel-empty" class="px-4 py-4 text-sm text-ok flex items-center gap-2">
      <span class="material-symbols-outlined text-[18px]">check_circle</span>
      No doubtful matches in the scanned source. The migration can proceed automatically.
    </div>

    <div v-else-if="queue" data-testid="review-panel-items" class="divide-y divide-warn/20">
      <div
        v-for="item in queue.items"
        :key="item.source_external_id"
        data-testid="review-panel-item"
        class="px-4 py-3 border-l-2 transition-colors hover:bg-surface/40"
        :class="rowBorderClass(item)"
      >
        <div class="grid grid-cols-1 lg:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)_auto] items-center gap-3 lg:gap-4">
          <!-- Left Column: Source track -->
          <div class="min-w-0" data-testid="review-source-column">
            <div class="text-[11px] font-semibold uppercase tracking-wider text-ink-2 mb-0.5">
              Source ({{ sourceServiceLabel }})
            </div>
            <p class="text-sm font-medium text-ink truncate" :title="item.title">{{ item.title }}</p>
            <p class="text-xs text-ink-2 truncate">
              <span>{{ item.artist }}</span>
              <template v-if="item.album"> · <span>{{ item.album }}</span></template>
              <template v-if="formatTrackDuration(item.duration_ms)">
                · <span data-testid="review-source-duration" class="tabular-nums">{{ formatTrackDuration(item.duration_ms) }}</span>
              </template>
              <template v-if="item.playlist_name"> · <span>{{ item.playlist_name }}</span></template>
            </p>
          </div>

          <!-- Center: Arrow + Row Status / Confidence / Decision Badges -->
          <div class="flex flex-wrap items-center gap-2 shrink-0">
            <span
              v-if="item.suggested_destination_track_id"
              class="material-symbols-outlined text-ink-2 text-[16px] hidden lg:inline-block"
              aria-hidden="true"
            >arrow_forward</span>
            <StatusIndicator
              data-testid="review-row-status"
              :tone="rowStatus(item).tone"
              :label="rowStatus(item).label"
            />
            <span
              data-testid="review-confidence"
              class="inline-flex items-center px-2 py-0.5 rounded-lg text-xs font-semibold border tabular-nums"
              :class="item.suggested_destination_track_id
                ? 'bg-warn/15 text-warn border-warn/30'
                : 'bg-error/15 text-error border-error/30'"
            >
              {{ item.suggested_destination_track_id ? `${Math.round(item.match_confidence * 100)}%` : 'No match' }}
            </span>
            <span
              v-if="item.decision_action"
              data-testid="review-decision"
              class="inline-flex items-center px-2 py-0.5 rounded-lg text-xs font-semibold border"
              :class="item.decision_action === 'match'
                ? 'bg-ok/15 text-ok border-ok/30'
                : 'bg-elevated text-ink-2 border-line'"
            >
              {{ item.decision_action === 'match' ? 'Accepted' : 'Skipped' }}
            </span>
          </div>

          <!-- Right Column: Suggested destination track -->
          <div class="min-w-0" data-testid="review-suggested-column">
            <div class="text-[11px] font-semibold uppercase tracking-wider text-ink-2 mb-0.5">
              Suggested match ({{ destinationServiceLabel }})
            </div>
            <template v-if="item.suggested_destination">
              <p
                data-testid="review-suggested-title"
                class="text-sm font-medium truncate"
                :class="textDiffers(item.title, item.suggested_destination.title) ? 'text-warn' : 'text-ink'"
                :title="item.suggested_destination.title"
              >
                <span
                  :class="textDiffers(item.title, item.suggested_destination.title) ? 'review-diff-highlight inline-flex items-center gap-1 max-w-full bg-warn/15 text-warn px-1 rounded border border-dashed border-warn/70' : ''"
                  :data-diff="textDiffers(item.title, item.suggested_destination.title) ? 'true' : undefined"
                >
                  <AppIcon
                    v-if="textDiffers(item.title, item.suggested_destination.title)"
                    :name="ICONS.status.warning"
                    size="xs"
                  />
                  <span class="truncate">{{ item.suggested_destination.title }}</span>
                  <span
                    v-if="textDiffers(item.title, item.suggested_destination.title)"
                    class="sr-only"
                  > (Differs from source)</span>
                </span>
              </p>
              <p class="text-xs text-ink-2 flex flex-wrap items-center gap-x-1 gap-y-0.5 mt-0.5">
                <span
                  data-testid="review-suggested-artist"
                  class="truncate max-w-full"
                  :class="textDiffers(item.artist, item.suggested_destination.artist) ? 'review-diff-highlight inline-flex items-center gap-1 bg-warn/15 text-warn px-1 rounded border border-dashed border-warn/70' : ''"
                  :data-diff="textDiffers(item.artist, item.suggested_destination.artist) ? 'true' : undefined"
                >
                  <AppIcon
                    v-if="textDiffers(item.artist, item.suggested_destination.artist)"
                    :name="ICONS.status.warning"
                    size="xs"
                  />
                  <span class="truncate">{{ item.suggested_destination.artist }}</span>
                  <span
                    v-if="textDiffers(item.artist, item.suggested_destination.artist)"
                    class="sr-only"
                  > (Differs from source)</span>
                </span>
                <template v-if="item.suggested_destination.album">
                  <span aria-hidden="true">·</span>
                  <span
                    data-testid="review-suggested-album"
                    class="truncate max-w-full"
                    :class="albumDiffers(item.album, item.suggested_destination.album) ? 'review-diff-highlight inline-flex items-center gap-1 bg-warn/15 text-warn px-1 rounded border border-dashed border-warn/70' : ''"
                    :data-diff="albumDiffers(item.album, item.suggested_destination.album) ? 'true' : undefined"
                  >
                    <AppIcon
                      v-if="albumDiffers(item.album, item.suggested_destination.album)"
                      :name="ICONS.status.warning"
                      size="xs"
                    />
                    <span class="truncate">{{ item.suggested_destination.album }}</span>
                    <span
                      v-if="albumDiffers(item.album, item.suggested_destination.album)"
                      class="sr-only"
                    > (Differs from source)</span>
                  </span>
                </template>
                <template v-if="formatTrackDuration(item.suggested_destination.duration_ms)">
                  <span aria-hidden="true">·</span>
                  <span data-testid="review-suggested-duration" class="tabular-nums shrink-0">
                    {{ formatTrackDuration(item.suggested_destination.duration_ms) }}
                  </span>
                  <span
                    v-if="durationDeltaLabel(item.duration_ms, item.suggested_destination.duration_ms)"
                    data-testid="review-diff-duration"
                    data-diff="true"
                    class="review-diff-highlight bg-warn/15 text-warn px-1 rounded border border-dashed border-warn/70 tabular-nums font-medium shrink-0"
                  >{{ durationDeltaLabel(item.duration_ms, item.suggested_destination.duration_ms) }}</span>
                </template>
                <template v-if="item.suggested_destination.quality">
                  <span aria-hidden="true">·</span>
                  <span data-testid="review-suggested-quality" class="shrink-0">{{ item.suggested_destination.quality }}</span>
                </template>
              </p>
            </template>
            <p v-else-if="item.suggested_destination_track_id" data-testid="review-suggested-id-fallback" class="text-xs text-ink-2 truncate">
              Track ID: {{ item.suggested_destination_track_id }}
            </p>
            <p v-else data-testid="review-no-suggestion" class="text-xs text-ink-3 italic">
              No automatic suggestion found — search manually or skip
            </p>
          </div>

          <!-- Compact Action Buttons -->
          <div class="flex flex-wrap items-center gap-2 shrink-0">
            <button
              v-if="item.suggested_destination_track_id"
              type="button"
              data-testid="review-use-suggestion"
              :disabled="busyId !== null"
              class="min-h-8 px-2.5 py-1 bg-ok/15 text-ok border border-ok/30 hover:bg-ok/25 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="decide(item, 'match', item.suggested_destination_track_id, item.suggested_destination)"
            >
              Use suggestion
            </button>
            <button
              type="button"
              data-testid="review-search-toggle"
              :disabled="busyId !== null"
              class="min-h-8 px-2.5 py-1 bg-accent-soft text-accent border border-accent/30 hover:bg-accent/20 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="toggleSearch(item)"
            >
              Search manually
            </button>
            <button
              v-if="item.decision_action !== 'skip'"
              type="button"
              data-testid="review-skip"
              :disabled="busyId !== null"
              class="min-h-8 px-2.5 py-1 bg-warn/15 text-warn border border-warn/30 hover:bg-warn/25 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="decide(item, 'skip')"
            >
              Skip
            </button>
            <button
              v-if="item.decision_action"
              type="button"
              data-testid="review-clear"
              :disabled="busyId !== null"
              class="min-h-8 px-2.5 py-1 bg-elevated text-ink-2 border border-line-control hover:bg-highest hover:text-ink disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="decide(item, 'clear')"
            >
              Undo
            </button>
          </div>
        </div>

        <p v-if="decisionErrors[item.source_external_id]" role="alert" data-testid="review-item-error" class="mt-2 text-xs text-error select-text">
          Could not save the decision: {{ decisionErrors[item.source_external_id] }}
        </p>

        <div v-if="searchingFor === item.source_external_id" data-testid="review-search" class="mt-3 rounded-lg border border-line bg-surface p-3">
          <div class="flex items-center gap-2">
            <input
              v-model="searchQuery"
              data-testid="review-search-input"
              type="text"
              :aria-label="`Search ${destinationServiceLabel} for this track`"
              class="flex-1 min-w-0 min-h-8 rounded-lg border border-line bg-surface text-ink px-3 py-2 text-sm"
              :placeholder="`Search ${destinationServiceLabel} for this track...`"
              @keyup.enter="runSearch"
            />
            <button
              type="button"
              data-testid="review-search-submit"
              :disabled="!searchQuery.trim() || searching"
              class="min-h-8 px-3 py-1 bg-accent text-on-accent disabled:opacity-40 rounded-lg text-xs font-medium"
              @click="runSearch"
            >
              {{ searching ? 'Searching...' : 'Search' }}
            </button>
          </div>
          <p v-if="searchMessage" class="mt-2 text-xs text-error" data-testid="review-search-message">{{ searchMessage }}</p>
          <div v-if="searchResults.length > 0" class="mt-2 space-y-1" data-testid="review-search-results">
            <button
              v-for="result in searchResults"
              :key="result.track_id"
              type="button"
              data-testid="review-search-result"
              :disabled="busyId !== null"
              class="w-full min-h-8 text-left px-3 py-2 rounded-lg hover:bg-elevated disabled:opacity-40 transition-colors"
              @click="decide(item, 'match', result.track_id, result)"
            >
              <span class="block text-sm font-medium text-ink truncate">{{ result.title }}</span>
              <span class="block text-xs text-ink-2 truncate">
                {{ result.artist }}<template v-if="result.album"> · {{ result.album }}</template>
                <template v-if="formatTrackDuration(result.duration_ms)"> · {{ formatTrackDuration(result.duration_ms) }}</template>
                <template v-if="result.quality"> · {{ result.quality }}</template>
              </span>
            </button>
          </div>
          <p v-else-if="searched && !searching" class="mt-2 text-xs text-ink-2" data-testid="review-search-empty">
            No results for "{{ searchedQuery }}" on {{ destinationServiceLabel }}.
          </p>
        </div>
      </div>
    </div>

    <div v-if="error && queue" data-testid="review-page-error" role="alert" class="px-4 py-2 text-xs text-error border-t border-warn/20 select-text">
      Could not scan further: {{ error }} The items above are kept; scan again to retry.
    </div>

    <div
      v-if="decisionMessage || (queue?.next_offset !== null && queue?.next_offset !== undefined)"
      class="px-4 py-3 bg-surface/60 border-t border-warn/20 flex flex-wrap items-center justify-between gap-3"
    >
      <div
        v-if="decisionMessage"
        data-testid="review-decision-message"
        class="inline-flex items-center gap-2 px-3 py-2 rounded-lg bg-ok/10 border border-ok/25 text-xs text-ok"
      >
        <span class="material-symbols-outlined text-[16px]" aria-hidden="true">check_circle</span>
        <span>{{ decisionMessage }}</span>
      </div>
      <div v-else />
      <button
        v-if="queue?.next_offset !== null && queue?.next_offset !== undefined"
        type="button"
        data-testid="review-scan-more"
        :disabled="loading"
        class="min-h-8 px-3 py-1 bg-accent text-on-accent hover:bg-accent-hover disabled:opacity-40 rounded-lg text-xs font-medium transition-colors shrink-0"
        @click="scanMore"
      >
        {{ loading ? 'Scanning...' : `Scan next ${pageSize} tracks` }}
      </button>
    </div>
  </section>
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
import { computed, ref, watch } from 'vue'
import { AppIcon, StatusIndicator, type StatusTone } from '@/components/ui'
import { ICONS } from '@/design/icons'
import {
  decideMigrationReviewItem,
  reviewMigrationCandidates,
  searchDestinationTrack,
} from '../api/migration'
import type {
  DestinationTrackMatch,
  MigrationOptions,
  MigrationReviewAction,
  MigrationReviewItem,
  MigrationReviewQueue,
} from '../api/types'

const props = defineProps<{
  active: boolean
  sourceService: string
  sourceAccountId: number | null
  destinationService: string
  destinationAccountId: number | null
  options: MigrationOptions
  playlistIds?: string[] | null
}>()

const pageSize = 50
const queue = ref<MigrationReviewQueue | null>(null)
const loading = ref(false)
const error = ref<string | null>(null)
const busyId = ref<string | null>(null)
const decisionMessage = ref<string | null>(null)
const searchingFor = ref<string | null>(null)
const searchQuery = ref('')
const searchResults = ref<DestinationTrackMatch[]>([])
const searching = ref(false)
const searched = ref(false)
const searchMessage = ref<string | null>(null)
const searchedQuery = ref('')
const decisionErrors = ref<Record<string, string>>({})
let searchToken = 0

const emit = defineEmits<{
  /** Change in the number of items the next migration will match. */
  (e: 'decided', matchedDelta: number): void
}>()

const threshold = computed(() => props.options.match_threshold)

const SERVICE_LABELS: Record<string, string> = {
  spotify: 'Spotify',
  qobuz: 'Qobuz',
  tidal: 'Tidal',
  deezer: 'Deezer',
  soundcloud: 'SoundCloud',
  apple_music: 'Apple Music',
}

function formatServiceLabel(service: string): string {
  const normalized = service.trim().toLowerCase()
  if (normalized in SERVICE_LABELS) return SERVICE_LABELS[normalized]
  return service ? service.charAt(0).toUpperCase() + service.slice(1) : ''
}

const sourceServiceLabel = computed(() => formatServiceLabel(props.sourceService))
const destinationServiceLabel = computed(() => formatServiceLabel(props.destinationService))

function normalizeCompareText(value: string | null | undefined): string {
  return (value ?? '').trim().toLowerCase().replace(/\s+/g, ' ')
}

function textDiffers(source: string | null | undefined, suggested: string | null | undefined): boolean {
  const a = normalizeCompareText(source)
  const b = normalizeCompareText(suggested)
  return Boolean(a && b && a !== b)
}

function albumDiffers(source: string | null | undefined, suggested: string | null | undefined): boolean {
  const a = normalizeCompareText(source)
  const b = normalizeCompareText(suggested)
  return Boolean(a && b && a !== b)
}

function formatTrackDuration(ms: number | null | undefined): string {
  if (!ms || ms <= 0) return ''
  const totalSeconds = Math.round(ms / 1000)
  const minutes = Math.floor(totalSeconds / 60)
  const seconds = totalSeconds % 60
  return `${minutes}:${seconds.toString().padStart(2, '0')}`
}

const DURATION_DIFF_THRESHOLD_MS = 3000

function durationDeltaLabel(sourceMs: number | null | undefined, suggestedMs: number | null | undefined): string {
  if (!sourceMs || sourceMs <= 0 || !suggestedMs || suggestedMs <= 0) return ''
  const diffMs = suggestedMs - sourceMs
  if (Math.abs(diffMs) <= DURATION_DIFF_THRESHOLD_MS) return ''
  const diffSeconds = Math.round(diffMs / 1000)
  if (diffSeconds === 0) return ''
  return diffSeconds > 0 ? `+${diffSeconds}s` : `${diffSeconds}s`
}

function rowBorderClass(item: MigrationReviewItem): string {
  if (item.decision_action === 'match') return 'border-l-ok'
  if (item.decision_action === 'skip') return 'border-l-line'
  if (item.suggested_destination_track_id) return 'border-l-warn'
  return 'border-l-error'
}

function rowStatus(item: MigrationReviewItem): { tone: StatusTone; label: string } {
  if (item.decision_action === 'match') return { tone: 'ok', label: 'Accepted' }
  if (item.decision_action === 'skip') return { tone: 'neutral', label: 'Skipped' }
  if (item.suggested_destination_track_id) return { tone: 'warn', label: 'Needs review' }
  return { tone: 'error', label: 'No match' }
}

let requestToken = 0

function resetPanel(): void {
  queue.value = null
  error.value = null
  decisionMessage.value = null
  searchingFor.value = null
  searchQuery.value = ''
  searchResults.value = []
  searched.value = false
  searchMessage.value = null
  decisionErrors.value = {}
}

async function loadPage(offset: number, append: boolean): Promise<void> {
  const token = ++requestToken
  loading.value = true
  error.value = null
  try {
    const page = await reviewMigrationCandidates(
      props.sourceService,
      props.destinationService,
      props.playlistIds ?? null,
      props.options,
      props.sourceAccountId,
      props.destinationAccountId,
      offset,
      pageSize,
    )
    if (token !== requestToken) return
    queue.value = append && queue.value
      ? { ...page, items: [...queue.value.items, ...page.items] }
      : page
  } catch (e) {
    if (token !== requestToken) return
    error.value = formatActionError(e)
  } finally {
    if (token === requestToken) loading.value = false
  }
}

async function reload(): Promise<void> {
  resetPanel()
  await loadPage(0, false)
}

async function scanMore(): Promise<void> {
  const offset = queue.value?.next_offset
  if (offset === null || offset === undefined) return
  await loadPage(offset, true)
}

function updateItem(item: MigrationReviewItem, action: MigrationReviewAction, destinationTrackId: string | null): void {
  const current = queue.value
  if (!current) return
  queue.value = {
    ...current,
    items: current.items.map(candidate => candidate.source_external_id === item.source_external_id
      ? {
          ...candidate,
          decision_action: action === 'clear' ? null : action,
          decision_destination_track_id: action === 'match' ? destinationTrackId : null,
        }
      : candidate),
  }
}

async function decide(
  item: MigrationReviewItem,
  action: MigrationReviewAction,
  destinationTrackId: string | null = null,
  destinationTrack: DestinationTrackMatch | null = null,
): Promise<void> {
  if (busyId.value) return
  busyId.value = item.source_external_id
  decisionMessage.value = null
  delete decisionErrors.value[item.source_external_id]
  const wasMatch = queue.value?.items.find(i => i.source_external_id === item.source_external_id)?.decision_action === 'match'
  try {
    await decideMigrationReviewItem(
      props.sourceService,
      props.destinationService,
      props.sourceAccountId,
      props.destinationAccountId,
      item.source_external_id,
      action,
      destinationTrackId,
    )
    updateItem(item, action, destinationTrackId)
    emit('decided', Number(action === 'match') - Number(wasMatch))
    const acceptedTrack = destinationTrack ?? (
      destinationTrackId && item.suggested_destination?.track_id === destinationTrackId
        ? item.suggested_destination
        : null
    )
    decisionMessage.value = action === 'clear'
      ? `Decision cleared for "${item.title}".`
      : action === 'skip'
        ? `"${item.title}" will be skipped by the next migration.`
        : acceptedTrack
          ? `"${item.title}" will migrate to "${acceptedTrack.title}" by ${acceptedTrack.artist} on ${destinationServiceLabel.value}.`
          : `"${item.title}" will migrate to the selected destination.`
    if (action === 'match') searchingFor.value = null
  } catch (e) {
    decisionErrors.value[item.source_external_id] = formatActionError(e)
  } finally {
    busyId.value = null
  }
}

function toggleSearch(item: MigrationReviewItem): void {
  if (searchingFor.value === item.source_external_id) {
    searchingFor.value = null
    return
  }
  searchingFor.value = item.source_external_id
  searchQuery.value = `${item.title} ${item.artist}`.trim()
  searchResults.value = []
  searched.value = false
  searchMessage.value = null
  searchToken++
  searching.value = false
}

async function runSearch(): Promise<void> {
  const query = searchQuery.value.trim()
  if (!query || searching.value) return
  const token = ++searchToken
  searching.value = true
  searchResults.value = []
  searchMessage.value = null
  searched.value = false
  try {
    const results = await searchDestinationTrack(
      props.destinationService,
      query,
      props.destinationAccountId,
    )
    if (token !== searchToken) return
    searchResults.value = results
    searchedQuery.value = query
    searched.value = true
  } catch (e) {
    if (token !== searchToken) return
    searchMessage.value = formatActionError(e)
  } finally {
    if (token === searchToken) searching.value = false
  }
}

watch(
  () => [
    props.active,
    props.sourceService,
    props.sourceAccountId,
    props.destinationService,
    props.destinationAccountId,
    props.playlistIds,
  ],
  () => {
    if (props.active && props.sourceService && props.destinationService) {
      void reload()
    }
  },
  { immediate: true, deep: true },
)
</script>

<style scoped>
@media (forced-colors: active) {
  .review-diff-highlight {
    border: 1px dashed CanvasText;
    color: CanvasText;
  }
}
</style>

<template>
  <section data-testid="migration-review-panel" class="mt-6 rounded-xl border border-warn/40 bg-warn/5 overflow-hidden">
    <div class="px-4 py-3 border-b border-warn/30">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 class="text-sm font-semibold text-ink">Review doubtful matches</h3>
          <p class="text-xs text-ink-2 mt-0.5">
            Only items without a match or below the {{ Math.round(threshold * 100) }}% threshold enter review.
            Everything else migrates automatically. Accept a destination or skip the item; the next migration applies it.
          </p>
        </div>
        <span v-if="queue" data-testid="review-progress" class="text-xs text-ink-2">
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
        class="px-4 py-3"
      >
        <div class="flex flex-wrap items-center gap-3">
          <div class="min-w-0 flex-1">
            <p class="text-sm font-medium text-ink truncate">{{ item.title }}</p>
            <p class="text-xs text-ink-2 truncate">
              {{ item.artist }}<template v-if="item.album"> · {{ item.album }}</template>
              <template v-if="item.playlist_name"> · {{ item.playlist_name }}</template>
            </p>
          </div>

          <span
            data-testid="review-confidence"
            class="px-2 py-1 rounded-full text-xs font-bold"
            :class="item.suggested_destination_track_id ? 'bg-warn/10 text-warn' : 'bg-error/10 text-error'"
          >
            {{ item.suggested_destination_track_id ? `${Math.round(item.match_confidence * 100)}%` : 'No match' }}
          </span>

          <span
            v-if="item.decision_action"
            data-testid="review-decision"
            class="px-2 py-1 rounded-full text-xs font-bold"
            :class="item.decision_action === 'match' ? 'bg-ok/10 text-ok' : 'bg-elevated text-ink-2'"
          >
            {{ item.decision_action === 'match' ? 'Accepted' : 'Skipped' }}
          </span>

          <div class="flex flex-wrap items-center gap-2">
            <button
              v-if="item.suggested_destination_track_id"
              type="button"
              data-testid="review-use-suggestion"
              :disabled="busyId !== null"
              class="min-h-8 px-3 py-1 bg-ok/10 text-ok hover:bg-ok/20 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="decide(item, 'match', item.suggested_destination_track_id)"
            >
              Use suggestion
            </button>
            <button
              type="button"
              data-testid="review-search-toggle"
              :disabled="busyId !== null"
              class="min-h-8 px-3 py-1 bg-accent-soft text-accent hover:bg-accent/20 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="toggleSearch(item)"
            >
              Search manually
            </button>
            <button
              v-if="item.decision_action !== 'skip'"
              type="button"
              data-testid="review-skip"
              :disabled="busyId !== null"
              class="min-h-8 px-3 py-1 bg-warn/10 text-warn hover:bg-warn/20 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="decide(item, 'skip')"
            >
              Skip
            </button>
            <button
              v-if="item.decision_action"
              type="button"
              data-testid="review-clear"
              :disabled="busyId !== null"
              class="min-h-8 px-3 py-1 bg-elevated text-ink-2 hover:bg-highest hover:text-ink disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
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
              :aria-label="`Search ${destinationService} for this track`"
              class="flex-1 min-w-0 min-h-8 rounded-lg border border-line bg-surface text-ink px-3 py-2 text-sm"
              :placeholder="`Search ${destinationService} for this track...`"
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
              @click="decide(item, 'match', result.track_id)"
            >
              <span class="block text-sm font-medium text-ink truncate">{{ result.title }}</span>
              <span class="block text-xs text-ink-2 truncate">{{ result.artist }}<template v-if="result.album"> · {{ result.album }}</template></span>
            </button>
          </div>
          <p v-else-if="searched && !searching" class="mt-2 text-xs text-ink-2" data-testid="review-search-empty">
            No results for "{{ searchedQuery }}" on {{ destinationService }}.
          </p>
        </div>
      </div>
    </div>

    <div v-if="error && queue" data-testid="review-page-error" role="alert" class="px-4 py-2 text-xs text-error border-t border-warn/20 select-text">
      Could not scan further: {{ error }} The items above are kept; scan again to retry.
    </div>

    <div v-if="decisionMessage" data-testid="review-decision-message" class="px-4 py-2 text-xs text-ok border-t border-warn/20">
      {{ decisionMessage }}
    </div>

    <div v-if="queue?.next_offset !== null && queue?.next_offset !== undefined" class="px-4 py-3 border-t border-warn/20">
      <button
        type="button"
        data-testid="review-scan-more"
        :disabled="loading"
        class="min-h-8 px-3 py-1 bg-elevated text-ink-2 hover:bg-highest hover:text-ink disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
        @click="scanMore"
      >
        {{ loading ? 'Scanning...' : `Scan next ${pageSize} tracks` }}
      </button>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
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
    error.value = e instanceof Error ? e.message : String(e)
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
    decisionMessage.value = action === 'clear'
      ? `Decision cleared for "${item.title}".`
      : action === 'skip'
        ? `"${item.title}" will be skipped by the next migration.`
        : `"${item.title}" will migrate to the selected destination.`
    if (action === 'match') searchingFor.value = null
  } catch (e) {
    decisionErrors.value[item.source_external_id] = e instanceof Error ? e.message : String(e)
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
    searchMessage.value = e instanceof Error ? e.message : String(e)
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

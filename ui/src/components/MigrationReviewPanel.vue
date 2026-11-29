<template>
  <section data-testid="migration-review-panel" class="mt-6 rounded-xl border border-amber-400/40 bg-amber-400/5 overflow-hidden">
    <div class="px-4 py-3 border-b border-amber-400/30">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 class="text-sm font-semibold text-gray-900 dark:text-white">Review doubtful matches</h3>
          <p class="text-xs text-text-secondary mt-0.5">
            Only items without a match or below the {{ Math.round(threshold * 100) }}% threshold enter review.
            Everything else migrates automatically. Accept a destination or skip the item; the next migration applies it.
          </p>
        </div>
        <span v-if="queue" data-testid="review-progress" class="text-xs text-text-secondary">
          Scanned {{ queue.scanned }} of {{ queue.total.toLocaleString() }}
        </span>
      </div>
    </div>

    <div v-if="loading && !queue" data-testid="review-panel-loading" class="flex items-center gap-2 px-4 py-4 text-sm text-text-secondary">
      <span class="material-symbols-outlined animate-spin text-primary text-[18px]">progress_activity</span>
      Looking for doubtful matches...
    </div>

    <div v-else-if="error" data-testid="review-panel-error" class="px-4 py-4">
      <p class="text-sm text-error">{{ error }}</p>
      <button
        type="button"
        data-testid="review-retry"
        class="mt-2 px-3 py-1.5 text-xs font-medium rounded-lg bg-primary text-on-accent hover:bg-primary-hover transition-colors"
        @click="reload"
      >
        Retry
      </button>
    </div>

    <div v-else-if="queue && queue.items.length === 0 && !queue.next_offset" data-testid="review-panel-empty" class="px-4 py-4 text-sm text-success flex items-center gap-2">
      <span class="material-symbols-outlined text-[18px]">check_circle</span>
      No doubtful matches in the scanned source. The migration can proceed automatically.
    </div>

    <div v-else-if="queue" data-testid="review-panel-items" class="divide-y divide-amber-400/20">
      <div
        v-for="item in queue.items"
        :key="item.source_external_id"
        data-testid="review-panel-item"
        class="px-4 py-3"
      >
        <div class="flex flex-wrap items-center gap-3">
          <div class="min-w-0 flex-1">
            <p class="text-sm font-medium text-gray-900 dark:text-white truncate">{{ item.title }}</p>
            <p class="text-xs text-text-secondary truncate">
              {{ item.artist }}<template v-if="item.album"> · {{ item.album }}</template>
              <template v-if="item.playlist_name"> · {{ item.playlist_name }}</template>
            </p>
          </div>

          <span
            data-testid="review-confidence"
            class="px-2 py-1 rounded-full text-xs font-bold"
            :class="item.suggested_destination_track_id ? 'bg-amber-500/10 text-amber-600 dark:text-amber-400' : 'bg-error/10 text-error'"
          >
            {{ item.suggested_destination_track_id ? `${Math.round(item.match_confidence * 100)}%` : 'No match' }}
          </span>

          <span
            v-if="item.decision_action"
            data-testid="review-decision"
            class="px-2 py-1 rounded-full text-xs font-bold"
            :class="item.decision_action === 'match' ? 'bg-success/10 text-success' : 'bg-gray-200 dark:bg-surface-highlight text-text-secondary'"
          >
            {{ item.decision_action === 'match' ? 'Accepted' : 'Skipped' }}
          </span>

          <div class="flex flex-wrap items-center gap-2">
            <button
              v-if="item.suggested_destination_track_id"
              type="button"
              data-testid="review-use-suggestion"
              :disabled="busyId !== null"
              class="px-3 py-1.5 bg-success/10 text-success hover:bg-success/20 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="decide(item, 'match', item.suggested_destination_track_id)"
            >
              Use suggestion
            </button>
            <button
              type="button"
              data-testid="review-search-toggle"
              :disabled="busyId !== null"
              class="px-3 py-1.5 bg-primary/10 text-primary hover:bg-primary/20 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="toggleSearch(item)"
            >
              Search manually
            </button>
            <button
              v-if="item.decision_action !== 'skip'"
              type="button"
              data-testid="review-skip"
              :disabled="busyId !== null"
              class="px-3 py-1.5 bg-amber-500/10 text-amber-600 dark:text-amber-400 hover:bg-amber-500/20 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="decide(item, 'skip')"
            >
              Skip
            </button>
            <button
              v-if="item.decision_action"
              type="button"
              data-testid="review-clear"
              :disabled="busyId !== null"
              class="px-3 py-1.5 bg-gray-100 dark:bg-surface-highlight text-text-secondary hover:bg-gray-200 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
              @click="decide(item, 'clear')"
            >
              Undo
            </button>
          </div>
        </div>

        <div v-if="searchingFor === item.source_external_id" data-testid="review-search" class="mt-3 rounded-lg border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark p-3">
          <div class="flex items-center gap-2">
            <input
              v-model="searchQuery"
              data-testid="review-search-input"
              type="text"
              class="flex-1 min-w-0 rounded-lg border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark px-3 py-1.5 text-sm"
              :placeholder="`Search ${destinationService} for this track...`"
              @keyup.enter="runSearch(item)"
            />
            <button
              type="button"
              data-testid="review-search-submit"
              :disabled="!searchQuery.trim() || searching"
              class="px-3 py-1.5 bg-primary text-on-accent disabled:opacity-40 rounded-lg text-xs font-medium"
              @click="runSearch(item)"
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
              class="w-full text-left px-3 py-2 rounded-lg hover:bg-gray-50 dark:hover:bg-surface-highlight disabled:opacity-40 transition-colors"
              @click="decide(item, 'match', result.track_id)"
            >
              <span class="block text-sm font-medium text-gray-900 dark:text-white truncate">{{ result.title }}</span>
              <span class="block text-xs text-text-secondary truncate">{{ result.artist }}<template v-if="result.album"> · {{ result.album }}</template></span>
            </button>
          </div>
          <p v-else-if="searched && !searching" class="mt-2 text-xs text-text-secondary" data-testid="review-search-empty">
            No results for "{{ searchQuery }}" on {{ destinationService }}.
          </p>
        </div>
      </div>
    </div>

    <div v-if="decisionMessage" data-testid="review-decision-message" class="px-4 py-2 text-xs text-success border-t border-amber-400/20">
      {{ decisionMessage }}
    </div>

    <div v-if="queue?.next_offset !== null && queue?.next_offset !== undefined" class="px-4 py-3 border-t border-amber-400/20">
      <button
        type="button"
        data-testid="review-scan-more"
        :disabled="loading"
        class="px-3 py-1.5 bg-gray-100 dark:bg-surface-highlight text-gray-700 dark:text-gray-300 hover:bg-gray-200 disabled:opacity-40 rounded-lg text-xs font-medium transition-colors"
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
    decisionMessage.value = action === 'clear'
      ? `Decision cleared for "${item.title}".`
      : action === 'skip'
        ? `"${item.title}" will be skipped by the next migration.`
        : `"${item.title}" will migrate to the selected destination.`
    if (action === 'match') searchingFor.value = null
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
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
}

async function runSearch(item: MigrationReviewItem): Promise<void> {
  if (!searchQuery.value.trim()) return
  searching.value = true
  searchMessage.value = null
  searched.value = false
  try {
    searchResults.value = await searchDestinationTrack(
      props.destinationService,
      searchQuery.value.trim(),
      props.destinationAccountId,
    )
    searched.value = true
    if (searchResults.value.length === 0) {
      searchMessage.value = `No results for "${searchQuery.value.trim()}".`
    }
  } catch (e) {
    searchMessage.value = e instanceof Error ? e.message : String(e)
  } finally {
    searching.value = false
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

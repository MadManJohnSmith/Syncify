<template>
  <div class="smart-playlist-builder space-y-4" data-testid="smart-playlist-builder">
    <SmartRuleGroupEditor
      :model-value="{ match: modelValue.match, rules: modelValue.rules }"
      :removable="false"
      @update:model-value="updateRoot"
    />

    <div class="grid gap-3 sm:grid-cols-2">
      <div class="rounded-xl border border-gray-200 dark:border-border-dark p-3">
        <label class="flex items-center gap-2 text-sm font-medium text-gray-700 dark:text-gray-300 mb-2">
          <input
            type="checkbox"
            :checked="sortEnabled"
            class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary"
            data-testid="smart-sort-toggle"
            @change="onSortToggle"
          >
          Sort results
        </label>
        <div v-if="sortEnabled" class="flex items-center gap-2">
          <select
            :value="modelValue.sort?.field ?? 'title'"
            class="flex-1 px-2 py-2 bg-gray-100 dark:bg-surface-highlight rounded-lg text-sm text-gray-900 dark:text-white"
            data-testid="smart-sort-field"
            @change="onSortFieldChange"
          >
            <option v-for="option in SMART_SORT_OPTIONS" :key="option.value" :value="option.value">
              {{ option.label }}
            </option>
          </select>
          <select
            :value="modelValue.sort?.direction ?? 'asc'"
            class="px-2 py-2 bg-gray-100 dark:bg-surface-highlight rounded-lg text-sm text-gray-900 dark:text-white"
            data-testid="smart-sort-direction"
            @change="onSortDirectionChange"
          >
            <option value="asc">Ascending</option>
            <option value="desc">Descending</option>
          </select>
        </div>
        <p v-else class="text-xs text-gray-500">Stable order by track id.</p>
      </div>

      <div class="rounded-xl border border-gray-200 dark:border-border-dark p-3">
        <label class="flex items-center gap-2 text-sm font-medium text-gray-700 dark:text-gray-300 mb-2">
          <input
            type="checkbox"
            :checked="limitEnabled"
            class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary"
            data-testid="smart-limit-toggle"
            @change="onLimitToggle"
          >
          Limit tracks
        </label>
        <div v-if="limitEnabled" class="flex items-center gap-2">
          <input
            v-model="limitDraft"
            type="number"
            :min="SMART_PLAYLIST_MIN_LIMIT"
            :max="SMART_PLAYLIST_MAX_LIMIT"
            step="1"
            class="w-28 px-3 py-2 bg-gray-100 dark:bg-surface-highlight rounded-lg text-sm text-gray-900 dark:text-white"
            data-testid="smart-limit-input"
            @change="commitLimitDraft"
          >
          <span class="text-xs text-gray-500">
            {{ SMART_PLAYLIST_MIN_LIMIT.toLocaleString() }}–{{ SMART_PLAYLIST_MAX_LIMIT.toLocaleString() }}
          </span>
        </div>
        <p v-else class="text-xs text-gray-500">No cap.</p>
      </div>
    </div>

    <div class="rounded-xl border border-gray-200 dark:border-border-dark p-3" data-testid="smart-preview">
      <div class="flex flex-wrap items-center gap-2">
        <p class="text-sm text-gray-600 dark:text-gray-400">
          <span class="font-medium text-gray-900 dark:text-white">Preview:</span>
          <span v-if="isPreviewing" class="inline-flex items-center gap-1 ml-1">
            <span class="material-symbols-outlined text-sm animate-spin">progress_activity</span>
            evaluating…
          </span>
          <span v-else-if="previewCancelled" class="ml-1" data-testid="smart-preview-cancelled">cancelled</span>
          <span v-else class="ml-1" data-testid="smart-preview-count">{{ preview?.count ?? 0 }} tracks</span>
        </p>
        <div class="ml-auto flex items-center gap-2">
          <button
            v-if="isPreviewing"
            type="button"
            class="px-2 py-1 text-xs rounded-lg border border-gray-300 dark:border-border-dark text-gray-600 dark:text-gray-400 hover:bg-gray-100 dark:hover:bg-surface-highlight"
            data-testid="smart-preview-cancel"
            @click="cancelPreview"
          >
            Cancel
          </button>
          <button
            type="button"
            :disabled="isPreviewing"
            class="px-2 py-1 text-xs rounded-lg bg-primary/10 text-primary hover:bg-primary/20 disabled:opacity-50"
            data-testid="smart-preview-refresh"
            @click="requestPreview"
          >
            Preview
          </button>
        </div>
      </div>

      <p v-if="previewError" class="mt-2 text-xs text-error" data-testid="smart-preview-error">{{ previewError }}</p>

      <ul
        v-else-if="preview && preview.tracks.length"
        class="mt-2 max-h-40 overflow-y-auto custom-scrollbar divide-y divide-gray-100 dark:divide-border-dark"
        data-testid="smart-preview-tracks"
      >
        <li
          v-for="track in preview.tracks"
          :key="track.id"
          class="py-1.5 flex items-center justify-between gap-3 text-xs"
        >
          <span class="truncate text-gray-700 dark:text-gray-300">
            {{ track.title }}<template v-if="track.artistName"> — {{ track.artistName }}</template>
          </span>
          <span class="shrink-0 text-gray-400">{{ track.playCount }} plays</span>
        </li>
      </ul>

      <p v-else-if="preview" class="mt-2 text-xs text-gray-500" data-testid="smart-preview-empty">
        No tracks match these rules.
      </p>

      <p v-if="preview && preview.count > preview.tracks.length" class="mt-2 text-xs text-gray-500">
        Showing the first {{ preview.tracks.length }} of {{ preview.count }}.
      </p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import type {
  SmartPlaylistPreview,
  SmartPlaylistRuleGroup,
  SmartPlaylistRulesDocument,
  SmartPlaylistSortDirection,
  SmartPlaylistSortField,
} from '@/api/types'
import { previewSmartPlaylist } from '@/api/playlists'
import {
  SMART_PLAYLIST_MAX_LIMIT,
  SMART_PLAYLIST_MIN_LIMIT,
  SMART_PLAYLIST_PREVIEW_PAGE_SIZE,
  SMART_SORT_OPTIONS,
  clampSmartPlaylistLimit,
  serializeSmartPlaylistRules,
} from '@/utils/smartPlaylistRules'
import SmartRuleGroupEditor from './SmartRuleGroupEditor.vue'

const PREVIEW_DEBOUNCE_MS = 300

const props = defineProps<{
  modelValue: SmartPlaylistRulesDocument
}>()

const emit = defineEmits<{
  (event: 'update:modelValue', value: SmartPlaylistRulesDocument): void
}>()

const preview = ref<SmartPlaylistPreview | null>(null)
const previewError = ref<string | null>(null)
const isPreviewing = ref(false)
const previewCancelled = ref(false)
const limitDraft = ref<string>(String(props.modelValue.limit ?? 100))
let previewTimer: ReturnType<typeof setTimeout> | null = null
let previewSeq = 0

const sortEnabled = computed(() => Boolean(props.modelValue.sort))
const limitEnabled = computed(() => props.modelValue.limit !== null && props.modelValue.limit !== undefined)

function updateRoot(group: SmartPlaylistRuleGroup) {
  emit('update:modelValue', {
    ...props.modelValue,
    match: group.match,
    rules: group.rules,
  })
}

function onSortToggle(event: Event) {
  const enabled = (event.target as HTMLInputElement).checked
  emit('update:modelValue', {
    ...props.modelValue,
    sort: enabled ? { field: 'title', direction: 'asc' } : null,
  })
}

function onSortFieldChange(event: Event) {
  const field = (event.target as HTMLSelectElement).value as SmartPlaylistSortField
  emit('update:modelValue', {
    ...props.modelValue,
    sort: { field, direction: props.modelValue.sort?.direction ?? 'asc' },
  })
}

function onSortDirectionChange(event: Event) {
  const direction = (event.target as HTMLSelectElement).value as SmartPlaylistSortDirection
  emit('update:modelValue', {
    ...props.modelValue,
    sort: { field: props.modelValue.sort?.field ?? 'title', direction },
  })
}

function onLimitToggle(event: Event) {
  const enabled = (event.target as HTMLInputElement).checked
  if (!enabled) {
    emit('update:modelValue', { ...props.modelValue, limit: null })
    return
  }
  const limit = clampSmartPlaylistLimit(limitDraft.value) ?? 100
  limitDraft.value = String(limit)
  emit('update:modelValue', { ...props.modelValue, limit })
}

function commitLimitDraft() {
  const limit = clampSmartPlaylistLimit(limitDraft.value)
  if (limit === null) {
    emit('update:modelValue', { ...props.modelValue, limit: null })
    return
  }
  limitDraft.value = String(limit)
  emit('update:modelValue', { ...props.modelValue, limit })
}

function schedulePreview() {
  // Invalida cualquier respuesta en vuelo: un documento nuevo no debe pintar
  // el recuento del documento anterior.
  previewSeq += 1
  if (previewTimer) clearTimeout(previewTimer)
  previewTimer = setTimeout(() => {
    previewTimer = null
    void requestPreview()
  }, PREVIEW_DEBOUNCE_MS)
}

async function requestPreview() {
  if (previewTimer) {
    clearTimeout(previewTimer)
    previewTimer = null
  }
  const seq = ++previewSeq
  isPreviewing.value = true
  previewError.value = null
  previewCancelled.value = false

  const rulesJson = serializeSmartPlaylistRules(props.modelValue)
  try {
    const result = await previewSmartPlaylist(rulesJson, 0, SMART_PLAYLIST_PREVIEW_PAGE_SIZE)
    if (seq !== previewSeq) return
    preview.value = result
  } catch (error) {
    if (seq !== previewSeq) return
    preview.value = null
    previewError.value = String(error)
  } finally {
    if (seq === previewSeq) isPreviewing.value = false
  }
}

function cancelPreview() {
  previewSeq += 1
  if (previewTimer) {
    clearTimeout(previewTimer)
    previewTimer = null
  }
  isPreviewing.value = false
  previewCancelled.value = true
}

watch(
  () => serializeSmartPlaylistRules(props.modelValue),
  () => schedulePreview(),
  { immediate: true },
)

watch(
  () => props.modelValue.limit,
  limit => {
    if (limit !== null && limit !== undefined) limitDraft.value = String(limit)
  },
)

onBeforeUnmount(() => {
  previewSeq += 1
  if (previewTimer) {
    clearTimeout(previewTimer)
    previewTimer = null
  }
})
</script>

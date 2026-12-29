<template>
  <div class="smart-playlist-builder space-y-4" data-testid="smart-playlist-builder">
    <SmartRuleGroupEditor
      :model-value="{ match: modelValue.match, rules: modelValue.rules }"
      :removable="false"
      @update:model-value="updateRoot"
    />

    <div class="grid gap-3 sm:grid-cols-2">
      <div class="rounded-xl border border-line bg-surface p-3">
        <label class="flex items-center gap-2 text-sm font-medium text-ink mb-2">
          <input
            type="checkbox"
            :checked="sortEnabled"
            class="w-4 h-4 rounded border-line text-accent focus:ring-accent"
            data-testid="smart-sort-toggle"
            @change="onSortToggle"
          >
          Sort results
        </label>
        <div v-if="sortEnabled" class="flex items-center gap-2">
          <select
            :value="modelValue.sort?.field ?? 'title'"
            aria-label="Sort field"
            class="filter-field flex-1 target-min"
            data-testid="smart-sort-field"
            @change="onSortFieldChange"
          >
            <option v-for="option in SMART_SORT_OPTIONS" :key="option.value" :value="option.value">
              {{ option.label }}
            </option>
          </select>
          <select
            :value="modelValue.sort?.direction ?? 'asc'"
            aria-label="Sort direction"
            class="filter-field target-min"
            data-testid="smart-sort-direction"
            @change="onSortDirectionChange"
          >
            <option value="asc">Ascending</option>
            <option value="desc">Descending</option>
          </select>
        </div>
        <p v-else class="text-xs text-ink-2">Default order.</p>
      </div>

      <div class="rounded-xl border border-line bg-surface p-3">
        <label class="flex items-center gap-2 text-sm font-medium text-ink mb-2">
          <input
            type="checkbox"
            :checked="limitEnabled"
            class="w-4 h-4 rounded border-line text-accent focus:ring-accent"
            data-testid="smart-limit-toggle"
            @change="onLimitToggle"
          >
          Limit tracks
        </label>
        <div v-if="limitEnabled" class="flex items-center gap-2">
          <input
            v-model="limitDraft"
            type="number"
            aria-label="Maximum number of tracks"
            :min="SMART_PLAYLIST_MIN_LIMIT"
            :max="SMART_PLAYLIST_MAX_LIMIT"
            step="1"
            class="form-field w-28 target-min"
            data-testid="smart-limit-input"
            @change="commitLimitDraft"
          >
          <span class="text-xs text-ink-2">
            {{ SMART_PLAYLIST_MIN_LIMIT.toLocaleString() }}–{{ SMART_PLAYLIST_MAX_LIMIT.toLocaleString() }}
          </span>
        </div>
        <p v-else class="text-xs text-ink-2">No cap.</p>
      </div>
    </div>

    <div class="rounded-xl border border-line bg-surface p-3" data-testid="smart-preview">
      <div class="flex flex-wrap items-center gap-2">
        <p class="text-sm text-ink-2">
          <span class="font-medium text-ink">Preview:</span>
          <span v-if="isPreviewing" class="inline-flex items-center gap-1 ml-1">
            <AppIcon :name="ICONS.status.loading" size="sm" class="animate-spin" />
            evaluating…
          </span>
          <span v-else-if="previewCancelled" class="ml-1" data-testid="smart-preview-cancelled">cancelled</span>
          <span v-else class="ml-1" data-testid="smart-preview-count">{{ preview?.count ?? 0 }} tracks</span>
        </p>
        <div class="ml-auto flex items-center gap-2">
          <button
            v-if="isPreviewing"
            type="button"
            class="btn btn--secondary btn--compact target-min text-xs"
            data-testid="smart-preview-cancel"
            @click="cancelPreview"
          >
            Cancel
          </button>
          <button
            type="button"
            :disabled="isPreviewing"
            class="btn btn--secondary btn--compact target-min text-xs text-accent-ink"
            data-testid="smart-preview-refresh"
            @click="requestPreview"
          >
            Preview
          </button>
        </div>
      </div>

      <div aria-live="assertive" aria-atomic="true">
        <p v-if="previewError" role="alert" class="mt-2 text-xs text-error" data-testid="smart-preview-error">{{ previewError }}</p>
      </div>

      <ul
        v-if="!previewError && preview && preview.tracks.length"
        class="mt-2 max-h-40 overflow-y-auto custom-scrollbar divide-y divide-line"
        data-testid="smart-preview-tracks"
      >
        <li
          v-for="track in preview.tracks"
          :key="track.id"
          class="py-2 flex items-center justify-between gap-3 text-xs"
        >
          <span class="truncate text-ink">
            {{ track.title }}<template v-if="track.artistName"> — {{ track.artistName }}</template>
          </span>
          <span class="shrink-0 text-ink-3">{{ track.playCount }} plays</span>
        </li>
      </ul>

      <p v-else-if="!previewError && preview" class="mt-2 text-xs text-ink-2" data-testid="smart-preview-empty">
        No tracks match these rules.
      </p>

      <p v-if="preview && preview.count > preview.tracks.length" class="mt-2 text-xs text-ink-2">
        Showing the first {{ preview.tracks.length }} of {{ preview.count }}.
      </p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { AppIcon } from '@/components/ui'
import { ICONS } from '@/design/icons'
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

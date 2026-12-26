<template>
  <div class="py-12 text-ink-2" data-testid="preview-loading">
    <div class="flex items-center justify-center gap-3">
      <span class="material-symbols-outlined animate-spin text-accent text-2xl">sync</span>
      <span data-testid="preview-progress-text">{{ text }}</span>
    </div>
    <div v-if="progress && progress.total > 0" class="mx-auto mt-4 h-2 w-full max-w-md overflow-hidden rounded-full bg-elevated">
      <div
        data-testid="preview-progress-bar"
        class="h-full rounded-full bg-accent transition-all duration-300"
        :style="{ width: `${Math.min(100, Math.max(0, progress.percent))}%` }"
      ></div>
    </div>
    <p v-if="etaText" data-testid="preview-progress-eta" class="mt-2 text-center text-xs">{{ etaText }}</p>
    <div class="mt-4 text-center">
      <button type="button" class="btn btn--secondary btn--compact" data-testid="cancel-comparison" @click="$emit('cancel')">
        Cancel comparison
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
/**
 * Indicator of the match dry run in flight (#863): the real
 * "tracks compared / total" counters the backend reports, plus an ETA once it
 * has a pace. Before the first event it only says the comparison is running.
 */
import { computed } from 'vue'
import type { MigrationPreviewProgress } from '../api/types'

const props = defineProps<{
  progress: MigrationPreviewProgress | null
}>()

defineEmits<{ (e: 'cancel'): void }>()

const fmt = (n: number) => n.toLocaleString('en-US')

/** The sentence shared with the reason that disables Start Transfer. */
const text = computed(() => previewProgressLabel(props.progress))

const etaText = computed(() => {
  const seconds = props.progress?.eta_seconds
  if (seconds === undefined || seconds === null) return ''
  if (seconds < 60) return `About ${seconds} s left`
  if (seconds < 3600) return `About ${Math.round(seconds / 60)} min left`
  return `About ${Math.floor(seconds / 3600)} h ${Math.round((seconds % 3600) / 60)} min left`
})

function previewProgressLabel(progress: MigrationPreviewProgress | null): string {
  if (!progress || progress.total <= 0) return 'Comparing tracks…'
  return `Comparing tracks… ${fmt(progress.compared)} / ${fmt(progress.total)}`
}
</script>

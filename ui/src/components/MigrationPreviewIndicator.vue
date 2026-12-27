<template>
  <div class="py-12 text-ink-2" data-testid="preview-loading">
    <div class="flex items-center justify-center gap-3">
      <span class="material-symbols-outlined animate-spin text-accent text-2xl" aria-hidden="true">sync</span>
      <span data-testid="preview-progress-text">{{ text }}</span>
    </div>
    <div v-if="progress && progress.total > 0" class="mx-auto mt-4 w-full max-w-md">
      <ProgressBar
        :value="progress.percent"
        label="Migration preview progress"
        fill-testid="preview-progress-bar"
      />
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
import { computed, onUnmounted, watch } from 'vue'
import ProgressBar from '@/components/ui/ProgressBar.vue'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import type { MigrationPreviewProgress } from '../api/types'

const props = defineProps<{
  progress: MigrationPreviewProgress | null
}>()

defineEmits<{ (e: 'cancel'): void }>()

const { announcePolite, announceProgress, clearProgressKey } = useLiveAnnouncer()
const ANNOUNCER_KEY = 'migration-preview'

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

watch(
  () => props.progress,
  (progress, prev) => {
    if (!progress || progress.total <= 0) {
      if (!prev) announcePolite('Comparing tracks…')
      return
    }
    const suffix = etaText.value ? `. ${etaText.value}` : ''
    announceProgress(
      ANNOUNCER_KEY,
      progress.percent,
      `${previewProgressLabel(progress)} (${Math.round(progress.percent)}%)${suffix}`,
    )
  },
  { immediate: true },
)

onUnmounted(() => {
  clearProgressKey(ANNOUNCER_KEY)
})
</script>

<template>
  <aside
    class="download-detail w-[340px] shrink-0 overflow-y-auto border-l border-gray-200 dark:border-border-dark bg-background-light dark:bg-background-dark p-4 text-xs"
    data-testid="download-detail"
    aria-label="Track details"
  >
    <div class="flex items-start gap-2">
      <div class="min-w-0 flex-1">
        <h2 class="truncate text-sm font-bold text-gray-900 dark:text-white" :title="row.title">{{ row.title }}</h2>
        <p class="truncate text-text-secondary">{{ row.artist }}<template v-if="row.album"> · {{ row.album }}</template></p>
        <p class="mt-1 font-semibold" :class="row.status === 'failed' ? 'text-error' : 'text-text-secondary'">{{ row.statusLabel }}</p>
      </div>
      <button type="button" aria-label="Close panel" class="rounded p-1 text-text-secondary hover:text-gray-900 dark:hover:text-white" @click="$emit('close')">
        <span class="material-symbols-outlined text-[18px]">close</span>
      </button>
    </div>

    <section v-if="row.failure" class="mt-3 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark p-3">
      <h3 class="text-sm font-semibold text-gray-900 dark:text-white">{{ row.failure.title }}</h3>
      <h4 class="mt-2 text-[10px] font-bold uppercase tracking-wider text-text-secondary">What happened</h4>
      <p class="select-text text-gray-700 dark:text-gray-300">{{ row.failure.what }}</p>
      <h4 class="mt-2 text-[10px] font-bold uppercase tracking-wider text-text-secondary">What you can do</h4>
      <p class="text-gray-700 dark:text-gray-300">{{ row.failure.todo }}</p>
      <div class="mt-3 flex flex-wrap gap-2">
        <button
          v-for="(action, index) in row.failure.actions"
          :key="action"
          type="button"
          :data-testid="`detail-action-${action}`"
          :class="['rounded-lg border px-2.5 py-1 font-semibold', index === 0 ? 'border-transparent bg-primary text-on-accent' : 'border-gray-200 dark:border-border-dark text-gray-700 dark:text-gray-200']"
          @click="$emit('action', action)"
        >
          {{ actionLabel(action, row) }}
        </button>
      </div>
    </section>

    <p v-if="row.status === 'downloading'" class="mt-3 rounded-lg bg-gray-100 dark:bg-surface-highlight p-2 text-text-secondary" data-testid="detail-active-notice">
      {{ row.note }}. The active download will finish; only queued rows can be cancelled.
    </p>
    <p v-else-if="row.status === 'queued'" class="mt-3 text-text-secondary">{{ row.note }}</p>

    <section
      v-if="row.status === 'complete'"
      class="quality-decision-box mt-3 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark p-3"
      :aria-label="`Quality decision for ${row.title}`"
    >
      <h4 class="text-[10px] font-bold uppercase tracking-wider text-text-secondary">Quality and provider</h4>
      <p><span class="text-text-secondary">Requested:</span> <strong>{{ row.requestedLabel }}</strong></p>
      <p v-if="originalServiceLabel">
        <span class="text-text-secondary">Original source:</span> <strong>{{ originalServiceLabel }}</strong>
      </p>
      <p>
        <span class="text-text-secondary">{{ originalServiceLabel ? 'Provider selected:' : 'Provider:' }}</span>
        <strong class="ml-1">{{ row.serviceLabel }}</strong>
      </p>
      <p>
        <span class="text-text-secondary">{{ row.belowRequest ? 'Received:' : 'Quality:' }}</span>
        <strong class="ml-1">{{ row.deliveredLabel ?? '—' }}</strong>
      </p>
      <p><span class="text-text-secondary">Result:</span> <strong :class="row.belowRequest ? 'text-amber-500' : 'text-emerald-500'">{{ row.resultLabel }}</strong></p>
      <p v-if="decisionReason"><span class="text-text-secondary">Reason:</span> <span class="select-text">{{ decisionReason }}</span></p>
    </section>

    <div class="mt-3 flex flex-wrap gap-2">
      <button v-if="row.status === 'complete'" type="button" data-testid="detail-folder" :disabled="!row.trackId" class="rounded-lg border border-gray-200 dark:border-border-dark px-2.5 py-1 font-semibold disabled:opacity-50" @click="$emit('folder')">
        Show in folder
      </button>
      <button v-if="row.status !== 'downloading'" type="button" data-testid="detail-remove" class="rounded-lg border border-gray-200 dark:border-border-dark px-2.5 py-1 font-semibold text-text-secondary hover:text-error" @click="$emit('remove')">
        Remove from list
      </button>
    </div>

    <dl class="mt-4 grid grid-cols-[80px_minmax(0,1fr)] gap-x-2 gap-y-1">
      <dt class="text-text-secondary">Job</dt><dd class="truncate">{{ jobLabel }}</dd>
      <dt class="text-text-secondary">Source</dt><dd>{{ row.serviceLabel }}</dd>
      <dt class="text-text-secondary">Account</dt><dd class="truncate" :title="row.accountLabel">{{ row.accountLabel }}</dd>
      <dt class="text-text-secondary">Asked for</dt><dd>{{ row.requestedLabel }}</dd>
      <dt class="text-text-secondary">Delivered</dt><dd>{{ row.deliveredLabel ?? '—' }}</dd>
      <dt class="text-text-secondary">Attempts</dt><dd>{{ attemptsLabel(item) }}</dd>
    </dl>

    <template v-if="item.phase_timings">
      <h4 class="mt-4 flex justify-between text-[10px] font-bold uppercase tracking-wider text-text-secondary">
        <span>Phase timings</span>
        <span v-if="item.phase_timings.total_duration_ms">Total: {{ formatDurationMs(item.phase_timings.total_duration_ms) }}</span>
      </h4>
      <ul>
        <li v-for="phase in timings" :key="phase.label" class="flex justify-between border-b border-gray-100 dark:border-border-dark py-0.5">
          <span class="text-text-secondary">{{ phase.label }}</span><span class="font-mono">{{ formatDurationMs(phase.ms) }}</span>
        </li>
      </ul>
    </template>

    <template v-if="item.timeline && item.timeline.length > 0">
      <h4 class="mt-4 text-[10px] font-bold uppercase tracking-wider text-text-secondary">Timeline</h4>
      <ul>
        <li v-for="(step, index) in item.timeline" :key="index" class="border-b border-gray-100 dark:border-border-dark py-0.5">
          {{ formatDownloadPhase(step.phase, { message: step.message }) }}
        </li>
      </ul>
    </template>

    <template v-if="technical.length > 0">
      <h4 class="mt-4 text-[10px] font-bold uppercase tracking-wider text-text-secondary">Technical detail</h4>
      <code class="select-text block break-all rounded-lg bg-gray-100 dark:bg-surface-highlight p-2 text-[11px] text-text-secondary" data-testid="detail-technical">
        <span v-for="line in technical" :key="line" class="block">{{ line }}</span>
      </code>
    </template>
    <button type="button" data-testid="detail-copy-report" class="mt-2 rounded-lg border border-gray-200 dark:border-border-dark px-2.5 py-1 font-semibold" @click="$emit('copy')">
      Copy report
    </button>
  </aside>
</template>

<script setup lang="ts">
/** Panel lateral de Descargas (#766): qué pasó con la pista y qué se puede hacer. */
import { computed } from 'vue'
import { formatServiceName } from '@/composables/useGlobalTasks'
import { formatDownloadPhase, formatDurationMs } from '@/utils/downloadPhase'
import type { FailureAction } from '@/utils/downloadFailure'
import { actionLabel, attemptsLabel, type DownloadRow, type EnrichedQueueItem } from '@/utils/downloadRow'

const props = defineProps<{
  row: DownloadRow
  item: EnrichedQueueItem
  jobLabel: string
}>()

defineEmits<{
  (e: 'action', action: FailureAction): void
  (e: 'remove'): void
  (e: 'folder'): void
  (e: 'copy'): void
  (e: 'close'): void
}>()

const originalServiceLabel = computed(() => {
  const original = props.item.original_service
  if (!original) return null
  const label = formatServiceName(original)
  return label === props.row.serviceLabel ? null : label
})

const decisionReason = computed(
  () => props.item.decision_reason || (props.row.belowRequest && props.item.effective_format === 'AAC' ? 'Provider returned AAC; lossy fallback is enabled' : null),
)

const timings = computed(() => {
  const t = props.item.phase_timings
  if (!t) return []
  return [
    { label: 'Transfer', ms: t.transfer_ms },
    { label: 'Validation', ms: t.validate_audio_ms },
    { label: 'Metadata', ms: t.metadata_duration_ms },
    { label: 'Lyrics', ms: t.lyrics_duration_ms },
    { label: 'Cover', ms: t.cover_duration_ms },
    { label: 'Tagging', ms: t.tagging_duration_ms },
  ]
})

/** El texto crudo del backend: se muestra, no se interpreta. */
const technical = computed(() => {
  const { failure_class, error_message, last_error, decision_reason } = props.item
  if (!props.row.failure) return []
  return [...new Set([failure_class, error_message, last_error, decision_reason].filter((line): line is string => Boolean(line)))]
})
</script>

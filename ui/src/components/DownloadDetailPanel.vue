<template>
  <aside
    class="download-detail w-[340px] max-w-full shrink-0 overflow-y-auto border-l border-line bg-base p-4 text-xs"
    data-testid="download-detail"
    aria-label="Track details"
  >
    <div class="flex items-start gap-2">
      <div class="min-w-0 flex-1">
        <h2 class="truncate text-sm font-bold text-ink" :title="row.title">{{ row.title }}</h2>
        <p class="truncate text-ink-2">{{ row.artist }}<template v-if="row.album"> · {{ row.album }}</template></p>
        <p class="mt-1 font-semibold" :class="row.status === 'failed' ? 'text-error' : 'text-ink-2'">{{ row.statusLabel }}</p>
      </div>
      <button type="button" aria-label="Close panel" class="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg text-ink-2 hover:bg-elevated hover:text-ink" @click="$emit('close')">
        <span class="material-symbols-outlined text-[18px]">close</span>
      </button>
    </div>

    <section v-if="row.failure" class="mt-3 rounded-xl border border-line bg-surface p-3" data-testid="detail-failure-card">
      <h3 class="text-sm font-semibold text-ink">{{ row.failure.title }}</h3>
      <h4 class="mt-2 text-[10px] font-bold uppercase tracking-wider text-ink-2">What happened</h4>
      <p class="select-text text-ink-2" data-testid="detail-failure-what">{{ row.failure.what }}</p>
      <ul
        v-if="row.failure.reasons && row.failure.reasons.length > 0"
        class="mt-1 list-disc space-y-1 pl-4 text-ink-2"
        data-testid="detail-failure-reasons"
      >
        <li v-for="reason in row.failure.reasons" :key="reason" class="select-text">{{ reason }}</li>
      </ul>
      <h4 class="mt-2 text-[10px] font-bold uppercase tracking-wider text-ink-2">What you can do</h4>
      <p class="text-ink-2" data-testid="detail-failure-todo">{{ row.failure.todo }}</p>
      <div class="mt-3 flex flex-wrap gap-2">
        <button
          v-for="(action, index) in row.failure.actions"
          :key="action"
          type="button"
          :data-testid="`detail-action-${action}`"
          :class="['min-h-8 rounded-lg border px-2.5 py-1 text-xs font-semibold', index === 0 ? 'border-transparent bg-accent text-on-accent hover:bg-accent-hover' : 'border-line-control text-ink-2 hover:bg-elevated hover:text-ink']"
          @click="$emit('action', action)"
        >
          {{ actionLabel(action, row) }}
        </button>
      </div>
    </section>

    <p v-if="row.status === 'downloading'" class="mt-3 rounded-lg bg-elevated p-2 text-ink-2" data-testid="detail-active-notice">
      {{ row.note }}
    </p>
    <p v-else-if="row.status === 'queued' || row.missing" class="mt-3 text-ink-2">{{ row.note }}</p>

    <section
      v-if="row.status === 'complete'"
      class="quality-decision-box mt-3 rounded-xl border border-line bg-surface p-3"
      :aria-label="`Quality decision for ${row.title}`"
    >
      <h4 class="text-[10px] font-bold uppercase tracking-wider text-ink-2">Quality and provider</h4>
      <p><span class="text-ink-2">Requested:</span> <strong>{{ row.requestedLabel }}</strong></p>
      <p v-if="originalServiceLabel">
        <span class="text-ink-2">Original source:</span> <strong>{{ originalServiceLabel }}</strong>
      </p>
      <p>
        <span class="text-ink-2">{{ originalServiceLabel ? 'Provider selected:' : 'Provider:' }}</span>
        <strong class="ml-1">{{ row.serviceLabel }}</strong>
      </p>
      <p>
        <span class="text-ink-2">{{ row.belowRequest ? 'Received:' : 'Quality:' }}</span>
        <strong class="ml-1">{{ row.deliveredLabel ?? '—' }}</strong>
      </p>
      <p><span class="text-ink-2">Result:</span> <strong :class="row.belowRequest ? 'text-warn' : 'text-ok'">{{ row.resultLabel }}</strong></p>
      <p v-if="decisionReason"><span class="text-ink-2">Reason:</span> <span class="select-text">{{ decisionReason }}</span></p>
    </section>

    <div class="mt-3 flex flex-wrap gap-2">
      <button v-if="row.status === 'complete'" type="button" data-testid="detail-folder" :disabled="!row.trackId" class="min-h-8 rounded-lg border border-line-control px-2.5 py-1 text-xs font-semibold hover:bg-elevated disabled:opacity-50" @click="$emit('folder')">
        Show in folder
      </button>
      <button v-if="row.blocked === 'auth'" type="button" data-testid="detail-reconnect" class="min-h-8 rounded-lg border border-line-control px-2.5 py-1 text-xs font-semibold hover:bg-elevated" @click="$emit('action', 'accounts')">
        {{ actionLabel('accounts', row) }}
      </button>
      <button v-if="row.status === 'cancelled'" type="button" data-testid="detail-requeue" class="min-h-8 rounded-lg border border-line-control px-2.5 py-1 text-xs font-semibold hover:bg-elevated" @click="$emit('requeue')">
        Queue again
      </button>
      <!-- D-08: una descarga en curso se puede cancelar; el backend aborta la transferencia. -->
      <button v-if="row.status === 'downloading'" type="button" data-testid="detail-cancel" class="min-h-8 rounded-lg border border-line-control px-2.5 py-1 text-xs font-semibold text-ink-2 hover:bg-elevated hover:text-error" @click="$emit('cancel')">
        Cancel download
      </button>
      <button v-if="row.status !== 'downloading'" type="button" data-testid="detail-remove" class="min-h-8 rounded-lg border border-line-control px-2.5 py-1 text-xs font-semibold text-ink-2 hover:bg-elevated hover:text-error" @click="$emit('remove')">
        Remove from list
      </button>
    </div>

    <dl class="mt-4 grid grid-cols-[80px_minmax(0,1fr)] gap-x-2 gap-y-1">
      <dt class="text-ink-2">Job</dt><dd class="truncate">{{ jobLabel }}</dd>
      <dt class="text-ink-2">Source</dt><dd>{{ row.serviceLabel }}</dd>
      <dt class="text-ink-2">Account</dt><dd class="truncate" :title="row.accountLabel">{{ row.accountLabel }}</dd>
      <dt class="text-ink-2">Asked for</dt><dd>{{ row.requestedLabel }}</dd>
      <dt class="text-ink-2">Delivered</dt><dd>{{ row.deliveredLabel ?? '—' }}</dd>
      <dt class="text-ink-2">Attempts</dt><dd>{{ attemptsLabel(item) }}</dd>
    </dl>

    <template v-if="item.phase_timings">
      <h4 class="mt-4 flex justify-between text-[10px] font-bold uppercase tracking-wider text-ink-2">
        <span>Phase timings</span>
        <span v-if="item.phase_timings.total_duration_ms">Total: {{ formatDurationMs(item.phase_timings.total_duration_ms) }}</span>
      </h4>
      <ul>
        <li v-for="phase in timings" :key="phase.label" class="flex justify-between border-b border-line py-0.5">
          <span class="text-ink-2">{{ phase.label }}</span><span class="font-mono">{{ formatDurationMs(phase.ms) }}</span>
        </li>
      </ul>
    </template>

    <template v-if="item.timeline && item.timeline.length > 0">
      <h4 class="mt-4 text-[10px] font-bold uppercase tracking-wider text-ink-2">Timeline</h4>
      <ul>
        <li v-for="(step, index) in item.timeline" :key="index" class="border-b border-line py-0.5">
          {{ formatDownloadPhase(step.phase, { message: step.message }) }}
        </li>
      </ul>
    </template>

    <details
      v-if="technical.length > 0"
      class="mt-4 rounded-lg border border-line bg-surface/60 p-2"
      data-testid="detail-technical-disclosure"
    >
      <summary
        class="cursor-pointer select-none text-xs font-semibold text-ink-2 hover:text-ink"
        data-testid="detail-technical-toggle"
      >
        Technical detail
      </summary>
      <code class="mt-2 select-text block break-all rounded-lg bg-elevated p-2 text-[11px] text-ink-2" data-testid="detail-technical">
        <span v-for="line in technical" :key="line" class="block">{{ line }}</span>
      </code>
    </details>
    <button type="button" data-testid="detail-copy-report" class="mt-2 min-h-8 rounded-lg border border-line-control px-2.5 py-1 text-xs font-semibold hover:bg-elevated" @click="$emit('copy')">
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
  (e: 'cancel'): void
  (e: 'requeue'): void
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

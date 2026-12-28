<template>
  <div class="transfer-panel">
    <!-- Not Started / Ready State -->
    <div v-if="!started" class="text-center py-12">
      <div class="w-24 h-24 mx-auto rounded-full bg-accent-soft flex items-center justify-center mb-6">
        <span class="material-symbols-outlined text-5xl text-accent">cloud_sync</span>
      </div>
      <h2 class="text-2xl font-bold text-ink mb-2">{{ readyTitle }}</h2>
      <p class="text-ink-2 mb-4 max-w-md mx-auto">{{ readyDescription }}</p>
      <p v-if="readyHint" class="text-xs text-ink-2 mb-6">{{ readyHint }}</p>

      <!-- Start failure (backend refused the migration) -->
      <div v-if="error" data-testid="transfer-error" class="select-text mb-6 mx-auto max-w-md rounded-lg border border-error/30 bg-error/5 p-4 text-sm text-error">
        {{ error }}
      </div>

      <!-- #863: why Start is off (preview still running, failed or missing) -->
      <p v-if="startDisabledReason" data-testid="start-disabled-reason" class="mb-4 text-sm text-warn">
        {{ startDisabledReason }}
      </p>

      <button @click="$emit('start')" data-testid="start-transfer-btn" :disabled="starting || !!startDisabledReason" class="px-8 py-4 bg-accent hover:bg-accent-hover text-on-accent rounded-xl text-lg font-semibold transition-colors shadow-lg shadow-accent/30 disabled:opacity-50 disabled:cursor-not-allowed">
        <span class="flex items-center gap-3">
          <span class="material-symbols-outlined text-[24px]">play_arrow</span>
          {{ startLabel }}
        </span>
      </button>
    </div>

    <!-- Transfer In Progress -->
    <div v-else-if="!complete" class="transfer-progress" data-testid="transfer-progress">
      <h2 class="text-2xl font-bold text-ink mb-2">Transferring...</h2>
      <p class="text-ink-2 mb-6">Please keep this window open until complete</p>

      <!-- Large Progress Bar -->
      <div class="mb-6">
        <div class="flex items-center justify-between mb-2">
          <span class="text-sm font-medium text-ink-2">{{ progress.current }} / {{ progress.total }} items</span>
          <span class="text-sm font-bold text-accent">{{ progress.percent }}%</span>
        </div>
        <ProgressBar :value="progress.percent" label="Transfer progress" />
        <div class="flex items-center justify-between mt-2 text-xs text-ink-2">
          <span data-testid="transfer-eta">{{ etaText }}</span>
          <span>{{ progress.speed }} items/min</span>
        </div>
      </div>

      <!-- Current Action -->
      <div class="flex items-center gap-3 mb-6 px-4 py-3 bg-accent-soft border border-accent/20 rounded-lg">
        <span class="material-symbols-outlined text-accent animate-spin text-xl">sync</span>
        <span class="text-sm text-ink-2">
          <span v-if="progress.currentKind === 'album' || progress.currentKind === 'artist'" class="mr-1 px-2 py-0.5 rounded-full text-label-sm font-bold bg-accent-soft text-accent" data-testid="current-kind-badge">{{ progress.currentKind }}</span>
          {{ progress.currentAction }}
        </span>
      </div>

      <!-- Activity Log (real entries, from migration-progress events) -->
      <div class="activity-log mb-6">
        <SectionHeading :level="3" class="text-sm font-semibold text-ink mb-2">Activity Log</SectionHeading>
        <div v-if="activityLog.length === 0" class="text-xs text-ink-2 py-2">Waiting for progress updates from the migration engine...</div>
        <ScrollRegion v-else label="Migration activity log" class="bg-lowest border border-line rounded-lg p-3 h-[160px] overflow-y-auto custom-scrollbar font-mono text-xs">
          <div
            v-for="log in activityLog"
            :key="log.id"
            class="log-entry flex items-start gap-2 py-1"
          >
            <span class="text-ink-3 shrink-0">{{ log.time }}</span>
            <span :class="log.status === 'ok' ? 'text-ok' : log.status === 'failed' ? 'text-error' : 'text-warn'"><span class="material-symbols-outlined text-[14px]" :aria-label="log.status">{{ log.status === 'ok' ? 'check' : log.status === 'failed' ? 'close' : 'remove' }}</span></span>
            <span class="text-ink-2">{{ log.message }}</span>
          </div>
        </ScrollRegion>
      </div>

      <!-- Status Summary -->
      <div class="grid grid-cols-3 gap-4 mb-6">
        <div class="text-center">
          <p class="text-2xl font-bold text-ok">{{ progress.transferred }}</p>
          <p class="text-xs text-ink-2">Transferred</p>
        </div>
        <div class="text-center">
          <p class="text-2xl font-bold text-error">{{ progress.failed }}</p>
          <p class="text-xs text-ink-2">Failed</p>
        </div>
        <div class="text-center">
          <p class="text-2xl font-bold text-ink-3">{{ progress.skipped }}</p>
          <p class="text-xs text-ink-2">Skipped</p>
        </div>
      </div>

      <!-- Cancel Button -->
      <div class="text-center">
        <button @click="$emit('cancel')" class="btn btn--danger">
          Cancel Transfer
        </button>
      </div>
    </div>

    <!-- Transfer Complete -->
    <div v-else class="transfer-complete text-center py-8 relative" data-testid="transfer-complete">
      <!-- M-19: celebration only when everything that had to move did. -->
      <div v-if="outcome.tone === 'success'" data-testid="transfer-confetti" class="confetti-container absolute inset-0 pointer-events-none overflow-hidden">
        <div v-for="i in 20" :key="i" :class="['confetti', `confetti-${i}`]"></div>
      </div>

      <div class="w-24 h-24 mx-auto rounded-full flex items-center justify-center mb-6 relative" :class="TONE_CLASSES[outcome.tone]">
        <span class="material-symbols-outlined text-5xl">{{ outcome.icon }}</span>
      </div>
      <h2 class="text-2xl font-bold text-ink mb-2" data-testid="transfer-outcome-title">{{ outcome.title }}</h2>
      <p class="text-ink-2 mb-8">{{ outcome.text }}</p>

      <!-- Summary (real final counts) -->
      <div class="bg-elevated rounded-xl p-6 mb-8 text-left max-w-md mx-auto">
        <div class="flex items-center justify-between py-2 border-b border-line">
          <span class="text-sm text-ink-2">Added</span>
          <span class="text-sm font-bold text-ok" data-testid="complete-transferred">{{ progress.transferred }} items</span>
        </div>
        <!-- M-16: lo que ya estaba en el destino no cuenta como transferido. -->
        <div class="flex items-center justify-between py-2 border-b border-line">
          <span class="text-sm text-ink-2">Already there</span>
          <span class="text-sm font-bold text-ink-2" data-testid="complete-preexisting">{{ progress.preexisting ?? 0 }} items</span>
        </div>
        <div class="flex items-center justify-between py-2 border-b border-line">
          <span class="text-sm text-ink-2">Failed</span>
          <button v-if="progress.failed > 0" @click="$emit('view-details', true)" data-testid="view-failed-details" class="inline-flex min-h-8 items-center text-sm font-bold text-error hover:underline">{{ progress.failed }} items (view details)</button>
          <span v-else class="text-sm font-bold text-ink-2">0 items</span>
        </div>
        <div class="flex items-center justify-between py-2">
          <span class="text-sm text-ink-2">Skipped</span>
          <span class="text-sm font-bold text-ink-3">{{ progress.skipped }} items</span>
        </div>
        <p v-if="breakdownText" class="pt-3 mt-1 border-t border-line text-xs text-ink-2" data-testid="complete-breakdown">Added: {{ breakdownText }}</p>
        <div v-else-if="breakdownError" class="pt-3 mt-1 border-t border-line" data-testid="complete-breakdown-error">
          <ErrorMessage
            variant="inline"
            title="Could not load transfer breakdown"
            :message="breakdownError"
            retry-label="Retry"
            retry-testid="retry-transfer-breakdown"
            @retry="$emit('retry-breakdown')"
          />
        </div>
      </div>

      <!-- Action Buttons -->
      <div class="flex items-center justify-center gap-4">
        <button @click="$emit('view-details', progress.failed > 0)" data-testid="view-job-details" class="btn btn--secondary">
          {{ progress.failed > 0 ? 'View failed items' : 'View details' }}
        </button>
        <button @click="$emit('reset')" class="btn btn--primary">
          New Migration
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
/**
 * Shared transfer screen for both assistant modes (4.2): the transfer wizard
 * and the service → service mode render the same real progress, activity log
 * and completion summary, driven entirely by migration-progress events.
 */
import { computed, type PropType } from 'vue'
import ErrorMessage from './ui/ErrorMessage.vue'
import ProgressBar from './ui/ProgressBar.vue'
import ScrollRegion from './ui/ScrollRegion.vue'
import SectionHeading from './ui/SectionHeading.vue'

/** One activity-log row derived from a migration-progress event. */
export interface MigrationActivityEntry {
  id: string
  time: string
  status: 'ok' | 'failed' | 'skipped'
  message: string
}

/** Display shape of the real progress state (computed from the event payload). */
export interface MigrationProgressDisplay {
  current: number
  total: number
  percent: number
  transferred: number
  /** M-16: ya estaban en el destino; no se escribieron. */
  preexisting?: number
  failed: number
  skipped: number
  currentAction: string
  /** Collection kind of the item being processed (M01/M02): '' | 'track' | 'album' | 'artist'. */
  currentKind: string
  eta: string
  speed: string
  /** Terminal status of the job, as the engine reported it. */
  status?: string
}

const props = defineProps({
  started: { type: Boolean, required: true },
  complete: { type: Boolean, required: true },
  starting: { type: Boolean, required: true },
  error: { type: String as PropType<string | null>, default: null },
  readyTitle: { type: String, default: 'Ready to transfer' },
  readyDescription: { type: String, required: true },
  readyHint: { type: String, default: '' },
  startLabel: { type: String, default: 'Start Transfer' },
  /** When set, Start Transfer is disabled and this text says why (#863). */
  startDisabledReason: { type: String, default: '' },
  progress: { type: Object as PropType<MigrationProgressDisplay>, required: true },
  activityLog: { type: Array as PropType<MigrationActivityEntry[]>, required: true },
  /** Items added per collection kind, read from the finished job. */
  breakdown: { type: Object as PropType<Record<string, number>>, default: () => ({}) },
  /** Inline error shown if reading the finished job breakdown failed. */
  breakdownError: { type: String as PropType<string | null>, default: null },
})

const TONE_CLASSES = {
  success: 'bg-ok/10 text-ok',
  warning: 'bg-warn/10 text-warn',
  error: 'bg-error/10 text-error',
  neutral: 'bg-elevated text-ink-2',
} as const

const outcome = computed<{ tone: keyof typeof TONE_CLASSES; icon: string; title: string; text: string }>(() => {
  const { status, failed, transferred, skipped, preexisting = 0 } = props.progress
  if (status === 'cancelled') {
    return { tone: 'neutral', icon: 'cancel', title: 'Transfer cancelled', text: 'The migration stopped before finishing.' }
  }
  if (status === 'failed' || (failed > 0 && transferred === 0 && preexisting === 0)) {
    return { tone: 'error', icon: 'error', title: 'Transfer failed', text: 'The migration did not finish successfully. Check the details for the reason.' }
  }
  if (failed > 0) {
    return { tone: 'warning', icon: 'warning', title: 'Transfer finished with errors', text: 'Some items could not be transferred.' }
  }
  if (transferred === 0 && preexisting === 0) {
    return {
      tone: 'neutral',
      icon: 'info',
      title: 'Nothing was transferred',
      text: skipped > 0 ? 'Every item was skipped.' : 'There was nothing to transfer.',
    }
  }
  return { tone: 'success', icon: 'celebration', title: 'Transfer complete!', text: 'Your music has been migrated successfully.' }
})

const etaText = computed(() => {
  const eta = props.progress.eta
  return !eta || eta === 'calculating...' ? 'Estimating time left…' : `~${eta} remaining`
})

const KIND_LABELS: Record<string, string> = { track: 'tracks', album: 'albums', artist: 'artists', playlist: 'playlist entries' }
const breakdownText = computed(() =>
  Object.entries(props.breakdown)
    .filter(([, count]) => count > 0)
    .map(([kind, count]) => `${count} ${KIND_LABELS[kind] ?? kind}`)
    .join(' · ')
)

defineEmits<{
  (e: 'start'): void
  (e: 'cancel'): void
  (e: 'view-details', expandFailed: boolean): void
  (e: 'reset'): void
  (e: 'retry-breakdown'): void
}>()
</script>

<style scoped>
.custom-scrollbar::-webkit-scrollbar {
  width: 8px;
  height: 8px;
}

.custom-scrollbar::-webkit-scrollbar-track {
  background: transparent;
}

.custom-scrollbar::-webkit-scrollbar-thumb {
  background: rgba(128, 128, 128, 0.3);
  border-radius: 4px;
}

.custom-scrollbar::-webkit-scrollbar-thumb:hover {
  background: rgba(128, 128, 128, 0.5);
}

/* Confetti animation */
.confetti-container {
  position: absolute;
  inset: 0;
  pointer-events: none;
}

.confetti {
  position: absolute;
  width: 10px;
  height: 10px;
  top: -10px;
  animation: confetti-fall 3s ease-out forwards;
}

@keyframes confetti-fall {
  0% {
    transform: translateY(0) rotate(0deg);
    opacity: 1;
  }
  100% {
    transform: translateY(400px) rotate(720deg);
    opacity: 0;
  }
}

.confetti-1 { left: 5%; background: var(--accent); animation-delay: 0s; }
.confetti-2 { left: 10%; background: var(--ok); animation-delay: 0.1s; }
.confetti-3 { left: 15%; background: var(--warn); animation-delay: 0.2s; }
.confetti-4 { left: 20%; background: var(--error); animation-delay: 0.3s; }
.confetti-5 { left: 25%; background: var(--info); animation-delay: 0.4s; }
.confetti-6 { left: 30%; background: var(--heart); animation-delay: 0.5s; }
.confetti-7 { left: 35%; background: var(--accent); animation-delay: 0.1s; }
.confetti-8 { left: 40%; background: var(--ok); animation-delay: 0.2s; }
.confetti-9 { left: 45%; background: var(--warn); animation-delay: 0.3s; }
.confetti-10 { left: 50%; background: var(--error); animation-delay: 0.4s; }
.confetti-11 { left: 55%; background: var(--info); animation-delay: 0s; }
.confetti-12 { left: 60%; background: var(--heart); animation-delay: 0.1s; }
.confetti-13 { left: 65%; background: var(--accent); animation-delay: 0.2s; }
.confetti-14 { left: 70%; background: var(--ok); animation-delay: 0.3s; }
.confetti-15 { left: 75%; background: var(--warn); animation-delay: 0.4s; }
.confetti-16 { left: 80%; background: var(--error); animation-delay: 0.5s; }
.confetti-17 { left: 85%; background: var(--info); animation-delay: 0s; }
.confetti-18 { left: 90%; background: var(--error); animation-delay: 0.1s; }
.confetti-19 { left: 92%; background: var(--accent); animation-delay: 0.2s; }
.confetti-20 { left: 95%; background: var(--ok); animation-delay: 0.3s; }
</style>

<template>
  <section
    v-if="jobs.length > 0 || paused"
    class="download-jobs-panel shrink-0 border-t border-line text-xs"
    data-testid="download-jobs-panel"
    aria-label="Download jobs"
  >
    <div v-if="paused" class="flex items-center gap-3 bg-warn/10 page-gutter py-2 text-warn" data-testid="queue-paused-banner">
      <span class="material-symbols-outlined text-[16px]">pause</span>
      <span class="font-semibold">The queue is paused. Nothing new downloads until you resume.</span>
      <button type="button" data-testid="queue-resume" :disabled="busy" class="min-h-8 rounded-lg border border-warn/40 px-3 py-1 text-xs font-semibold hover:bg-warn/10 disabled:opacity-50" @click="$emit('resume')">
        Resume
      </button>
    </div>

    <template v-if="jobs.length > 0">
      <div class="flex items-center gap-2 page-gutter py-2 text-[11px] text-ink-2">
        <span class="font-bold uppercase tracking-wider">Jobs</span>
        <span>{{ jobs.length }}</span>
        <span v-if="terminalCount > 0">· {{ terminalCount }} finished</span>
        <button
          type="button"
          class="ml-auto min-h-8 rounded-lg px-2 py-1 text-xs font-semibold hover:bg-elevated hover:text-ink disabled:opacity-40 disabled:cursor-not-allowed"
          :disabled="terminalCount === 0 || clearing"
          data-testid="job-clear-finished"
          title="Remove finished jobs from this list; the downloads ledger stays intact"
          @click="$emit('clear')"
        >
          Clear finished
        </button>
      </div>

      <div class="max-h-[112px] overflow-y-auto custom-scrollbar">
        <article
          v-for="job in jobs"
          :key="job.id"
          data-testid="download-job-row"
          :data-job-id="job.id"
          :class="['download-job-row flex h-9 items-center gap-3 whitespace-nowrap page-gutter hover:bg-elevated/50', selectedJobId === job.id ? 'bg-elevated' : '']"
        >
          <button
            type="button"
            class="min-w-0 min-h-8 flex-1 truncate rounded text-left text-xs font-semibold text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-accent"
            :title="job.error || `Show only the tracks of ${jobTitle(job)}`"
            :aria-pressed="selectedJobId === job.id"
            data-testid="job-select"
            @click="$emit('select', job.id)"
          >
            {{ jobTitle(job) }} <span class="font-normal text-ink-2">#{{ job.id }}</span>
            <span v-if="job.error" class="ml-2 font-normal text-error">{{ job.error }}</span>
          </button>
          <span class="hidden max-w-[140px] truncate text-ink-2 2xl:inline" data-testid="job-account">{{ accountLabel(job) }}</span>
          <span class="hidden text-ink-2 xl:inline" data-testid="job-quality">{{ qualityLabel(job.qualityPreference) }}</span>
          <div class="w-24 shrink-0" :title="`${counts(job).percent}% of the job finished`">
            <ProgressBar
              :value="counts(job).percent"
              size="xs"
              :label="`${jobTitle(job)} progress`"
              fill-testid="job-progress-bar"
            />
          </div>
          <span class="w-9 text-right font-mono" data-testid="job-percent">{{ counts(job).percent }}%</span>
          <span class="text-ink-2" data-testid="job-counters">
            <b class="text-ok" data-testid="job-counter-completed">{{ counts(job).completed.toLocaleString() }}</b>/<b data-testid="job-counter-requested">{{ counts(job).requested.toLocaleString() }}</b>
            · <b data-testid="job-counter-downloading">{{ counts(job).downloading.toLocaleString() }}</b> active
            · <b data-testid="job-counter-queued">{{ counts(job).queued.toLocaleString() }}</b> queued
            · <b class="text-error" data-testid="job-counter-failed">{{ counts(job).failed.toLocaleString() }}</b> failed
            · <b data-testid="job-counter-skipped">{{ counts(job).skipped.toLocaleString() }}</b> skipped
          </span>
          <span v-if="liveStats(job)" class="text-ink-2 tabular-nums" data-testid="job-speed">{{ liveStats(job) }}</span>
          <span
            :class="['w-16 text-[10px] font-bold uppercase', statusMeta(job).textClass]"
            data-testid="job-status"
          >{{ statusMeta(job).label }}</span>
          <button
            type="button"
            class="min-h-8 rounded-lg px-2 py-1 text-xs font-semibold hover:bg-elevated disabled:opacity-30 disabled:cursor-not-allowed"
            :disabled="busy || counts(job).queued === 0 || statusMeta(job).status !== 'running'"
            data-testid="job-cancel"
            :title="cancelTitle(job)"
            @click="$emit('cancel', job.id)"
          >
            Cancel pending
          </button>
          <button
            type="button"
            class="min-h-8 rounded-lg px-2 py-1 text-xs font-semibold text-warn hover:bg-warn/10 disabled:opacity-30 disabled:cursor-not-allowed"
            :disabled="busy || counts(job).failed === 0"
            data-testid="job-retry"
            title="Requeue only this job's failed tracks"
            @click="$emit('retry', job.id)"
          >
            Retry failed
          </button>
        </article>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { qualityTierLabel } from '@/utils/downloadQuality'
import { parseSqliteUtc } from '@/utils/statusTelemetry'
import { computed, watch } from 'vue'
import ProgressBar from '@/components/ui/ProgressBar.vue'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import type { DownloadJob, DownloadJobProgress, DownloadJobStatus } from '@/api/downloadJobs'
import { formatServiceName } from '@/utils/serviceMetadata'
import { formatEta, formatSpeed } from '@/utils/downloadRow'

const props = defineProps<{
  jobs: DownloadJob[]
  progress: Record<number, DownloadJobProgress>
  accountLabels: Record<number, string>
  busy?: boolean
  clearing?: boolean
  /** El worker está en pausa: hay que decirlo (#766). */
  paused?: boolean
  selectedJobId?: number | null
  /** KB/s que suman las pistas activas de cada trabajo, si hay dato. */
  speeds?: Record<number, number>
}>()

defineEmits<{
  (e: 'cancel', jobId: number): void
  (e: 'retry', jobId: number): void
  (e: 'clear'): void
  (e: 'resume'): void
  (e: 'select', jobId: number): void
}>()

interface JobCounts {
  requested: number
  queued: number
  downloading: number
  completed: number
  failed: number
  skipped: number
  percent: number
}

const STATUS_META: Record<DownloadJobStatus, { label: string; textClass: string }> = {
  running: { label: 'Running', textClass: 'text-accent' },
  completed: { label: 'Completed', textClass: 'text-ok' },
  partial: { label: 'Partial', textClass: 'text-warn' },
  cancelled: { label: 'Cancelled', textClass: 'text-ink-2' },
  failed: { label: 'Failed', textClass: 'text-error' },
}

const terminalCount = computed(
  () => props.jobs.filter((job) => isTerminal(statusMeta(job).status)).length,
)

const { announcePolite, announceAssertive } = useLiveAnnouncer()

watch(
  () => props.paused,
  (isPaused, wasPaused) => {
    if (isPaused && !wasPaused) {
      announcePolite('The queue is paused. Nothing new downloads until you resume.')
    }
  },
  { immediate: true },
)

const lastJobStatuses = new Map<number, DownloadJobStatus>()
watch(
  () => props.jobs.map((job) => ({ id: job.id, title: jobTitle(job), meta: statusMeta(job) })),
  (entries) => {
    const activeIds = new Set<number>()
    for (const entry of entries) {
      activeIds.add(entry.id)
      const prev = lastJobStatuses.get(entry.id)
      if (prev !== undefined && prev !== entry.meta.status && isTerminal(entry.meta.status)) {
        const msg = `${entry.title}: ${entry.meta.label}`
        if (entry.meta.status === 'failed') {
          announceAssertive(msg)
        } else {
          announcePolite(msg)
        }
      }
      lastJobStatuses.set(entry.id, entry.meta.status)
    }
    for (const id of Array.from(lastJobStatuses.keys())) {
      if (!activeIds.has(id)) lastJobStatuses.delete(id)
    }
  },
  { immediate: true },
)

function isTerminal(status: DownloadJobStatus): boolean {
  return status !== 'running'
}

function statusMeta(job: DownloadJob): { status: DownloadJobStatus; label: string; textClass: string } {
  const event = props.progress[job.id]
  // A persisted terminal state (cancel/retry command) wins over a stale
  // progress sample still in flight.
  const status = (job.status && job.status !== 'running' ? job.status : event?.status || job.status || 'running') as DownloadJobStatus
  const meta = STATUS_META[status] || STATUS_META.running
  return { status, ...meta }
}

function counts(job: DownloadJob): JobCounts {
  const event = props.progress[job.id]
  const requested = event?.total || job.requestedCount || job.estimatedCount || 0
  const completed = Math.max(event?.completed ?? 0, job.completedCount || 0)
  const failed = Math.max(event?.failed ?? 0, job.failedCount || 0)
  const skipped = Math.max(event?.skipped ?? 0, job.skippedCount || 0)
  // Without a live event (for example, a job inherited after a restart) the
  // persisted counters still let the panel show the pending work as queued.
  const pending = Math.max(0, requested - completed - failed - skipped)
  const queued = event?.queued ?? (statusMeta(job).status === 'running' ? pending : 0)
  const downloading = event?.downloading ?? 0
  const finished = completed + failed + (event?.cancelled ?? 0) + skipped
  const percent = event
    ? Math.round(event.percent)
    : requested > 0
      ? Math.min(100, Math.round((finished / requested) * 100))
      : 0
  return { requested, queued, downloading, completed, failed, skipped, percent }
}

/**
 * Tiempo restante de un trabajo en marcha: lo que falta entre el ritmo con que
 * ha ido terminando pistas desde que empezó. Sin pistas terminadas no hay ritmo
 * y no se inventa un tiempo.
 */
function jobEtaSeconds(job: DownloadJob): number | null {
  const jobCounts = counts(job)
  if (statusMeta(job).status !== 'running') return null
  const finished = jobCounts.completed + jobCounts.failed + jobCounts.skipped
  const remaining = jobCounts.requested - finished
  if (finished <= 0 || remaining <= 0 || !job.startedAt) return null
  // D-21: started_at es UTC de SQLite sin zona; leído como local, el ETA se
  // desviaba 6 h en México.
  const startedMs = parseSqliteUtc(job.startedAt)?.getTime() ?? NaN
  if (!Number.isFinite(startedMs)) return null
  const elapsed = (Date.now() - startedMs) / 1000
  if (elapsed <= 0) return null
  return (remaining * elapsed) / finished
}

/** «2.0 MB/s · 4m left» para un trabajo en marcha; vacío si no hay dato. */
function liveStats(job: DownloadJob): string {
  if (statusMeta(job).status !== 'running') return ''
  const kbps = props.speeds?.[job.id] ?? 0
  const eta = formatEta(jobEtaSeconds(job))
  return [kbps > 0 ? formatSpeed(kbps) : '', eta ? `${eta} left` : ''].filter(Boolean).join(' · ')
}

function jobTitle(job: DownloadJob): string {
  if (job.label) return job.label
  const source = job.sourceService ? ` from ${formatServiceName(job.sourceService)}` : ''
  return `${job.kind || 'download'} job${source}`
}

function accountLabel(job: DownloadJob): string {
  const id = job.preferredAccountId
  if (id != null && props.accountLabels[id]) return props.accountLabels[id]
  return 'Automatic'
}

function qualityLabel(quality: string | null | undefined): string {
  // C-11: nombres de la tabla única de niveles.
  return qualityTierLabel(quality)
}

function cancelTitle(job: DownloadJob): string {
  const jobCounts = counts(job)
  if (jobCounts.downloading > 0) {
    return 'Only queued rows are cancelled; the active download will finish'
  }
  if (jobCounts.queued === 0) return 'No queued tracks to cancel'
  return 'Cancel the queued tracks of this job'
}
</script>

<style scoped>
/* X-47: wrap job metrics cleanly on narrow panes instead of clipping horizontally. */
@container page-content (max-width: 720px) {
  .download-job-row {
    flex-wrap: wrap;
    height: auto;
    padding-block: var(--space-2);
    row-gap: var(--space-1);
    white-space: normal;
  }
}
</style>

<template>
  <section
    v-if="jobs.length"
    class="rounded-xl border border-line bg-surface p-3 mb-4"
    data-testid="download-job-status-list"
  >
    <div class="flex items-center justify-between gap-2 mb-2">
      <h2 class="text-xs font-bold uppercase tracking-wide text-ink-2">Downloads started here</h2>
      <button
        type="button"
        class="btn btn--ghost btn--compact target-min text-xs font-semibold text-accent-ink"
        data-testid="download-job-open"
        @click="emit('open')"
      >View in Downloads</button>
    </div>
    <ul class="space-y-2">
      <li
        v-for="job in jobs"
        :key="job.id"
        class="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs"
        data-testid="download-job-status"
        :data-job-id="job.id"
        :data-terminal="job.terminal ? 'true' : 'false'"
      >
        <span class="font-medium text-ink truncate max-w-[16rem]" data-testid="download-job-label">{{ job.label }}</span>
        <span class="font-mono text-ink-3">#{{ job.id }}</span>
        <AppBadge :tone="statusTone(job)" class="uppercase" data-testid="download-job-status">
          {{ job.status }}
        </AppBadge>
        <span class="font-mono text-ink-2" data-testid="download-job-percent">{{ job.percent }}%</span>
        <span v-if="job.completed > 0" class="text-ok">{{ job.completed }} done</span>
        <span v-if="job.failed > 0" class="text-error">{{ job.failed }} failed</span>
        <span v-if="job.skipped > 0" class="text-ink-2">{{ job.skipped }} skipped</span>
        <p v-if="job.error" class="basis-full text-error" data-testid="download-job-error">{{ job.error }}</p>
      </li>
    </ul>
  </section>
</template>

<script setup lang="ts">
/**
 * P17 (#148): estado compacto de los jobs creados desde la vista. No sustituye
 * al panel de Descargas: es el acuse inmediato para búsqueda y Favoritos.
 */
import { AppBadge } from '@/components/ui'
import type { TrackedDownloadJob } from '@/composables/useTrackedDownloadJobs'

defineProps<{ jobs: TrackedDownloadJob[] }>()

const emit = defineEmits<{ open: [] }>()

function statusTone(job: TrackedDownloadJob): 'ok' | 'warn' | 'error' | 'neutral' | 'accent' {
  switch (job.status) {
    case 'completed':
      return 'ok'
    case 'partial':
      return 'warn'
    case 'failed':
      return 'error'
    case 'cancelled':
      return 'neutral'
    default:
      return 'accent'
  }
}
</script>

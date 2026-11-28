<template>
  <section
    v-if="jobs.length"
    class="rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark p-3 mb-4"
    data-testid="download-job-status-list"
  >
    <div class="flex items-center justify-between gap-2 mb-2">
      <h2 class="text-xs font-bold uppercase tracking-wide text-text-secondary">Downloads started here</h2>
      <button
        type="button"
        class="text-xs font-semibold text-primary hover:underline"
        data-testid="download-job-open"
        @click="emit('open')"
      >View in Downloads</button>
    </div>
    <ul class="space-y-1.5">
      <li
        v-for="job in jobs"
        :key="job.id"
        class="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs"
        data-testid="download-job-status"
        :data-job-id="job.id"
        :data-terminal="job.terminal ? 'true' : 'false'"
      >
        <span class="font-medium text-ink truncate max-w-[16rem]" data-testid="download-job-label">{{ job.label }}</span>
        <span class="font-mono text-gray-400">#{{ job.id }}</span>
        <span :class="['px-1.5 py-0.5 rounded text-[10px] font-bold uppercase', statusClass(job)]" data-testid="download-job-status">
          {{ job.status }}
        </span>
        <span class="font-mono text-text-secondary" data-testid="download-job-percent">{{ job.percent }}%</span>
        <span v-if="job.completed > 0" class="text-success">{{ job.completed }} done</span>
        <span v-if="job.failed > 0" class="text-error">{{ job.failed }} failed</span>
        <span v-if="job.skipped > 0" class="text-text-secondary">{{ job.skipped }} skipped</span>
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
import type { TrackedDownloadJob } from '@/composables/useTrackedDownloadJobs'

defineProps<{ jobs: TrackedDownloadJob[] }>()

const emit = defineEmits<{ open: [] }>()

function statusClass(job: TrackedDownloadJob): string {
  switch (job.status) {
    case 'completed':
      return 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400'
    case 'partial':
      return 'bg-amber-500/10 text-amber-600 dark:text-amber-400'
    case 'failed':
      return 'bg-rose-500/10 text-rose-600 dark:text-rose-400'
    case 'cancelled':
      return 'bg-gray-400/10 text-text-secondary'
    default:
      return 'bg-primary/10 text-primary'
  }
}
</script>

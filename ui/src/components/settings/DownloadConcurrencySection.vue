<template>
  <section class="space-y-4" data-testid="download-concurrency-section">
    <div class="flex flex-col sm:flex-row sm:items-center justify-between gap-4 p-4 bg-shell border border-line rounded-lg">
      <div>
        <h4 class="font-medium text-ink">Download concurrency</h4>
        <p class="text-xs text-ink-2 mt-0.5">Parallel tracks downloading at once (1 - 10). Current: {{ currentThreads }}</p>
      </div>
      <div class="flex flex-wrap items-center gap-2 p-1 bg-elevated rounded-lg border border-line">
        <button
          v-for="threads in THREAD_OPTIONS"
          :key="threads"
          type="button"
          :class="[
            'min-h-8 px-3 py-1 text-xs font-semibold rounded-md transition-all cursor-pointer',
            currentThreads === threads
              ? 'bg-accent text-on-accent shadow-sm'
              : 'text-ink-2 hover:text-ink hover:bg-surface'
          ]"
          :title="`Set ${threads} concurrent download thread${threads > 1 ? 's' : ''}`"
          @click="downloadSettings.setMaxConcurrent(threads)"
        >
          {{ threads }} {{ threads === 1 ? 'Thread' : 'Threads' }}
        </button>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, onMounted } from 'vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'

const THREAD_OPTIONS = [1, 2, 3, 4, 5, 6, 8, 10]

const downloadSettings = useDownloadSettings()
const currentThreads = computed(() =>
  parseInt(downloadSettings.generalSettings.concurrentDownloads || '3', 10),
)

onMounted(() => {
  void downloadSettings.loadSettings()
})
</script>

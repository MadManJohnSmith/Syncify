<template>
  <section class="space-y-4" data-testid="download-concurrency-section">
    <div class="flex flex-col sm:flex-row sm:items-center justify-between gap-4 p-4 bg-gray-50 dark:bg-surface-highlight rounded-lg">
      <div>
        <h4 class="font-medium text-gray-900 dark:text-white">Download concurrency</h4>
        <p class="text-xs text-text-secondary mt-0.5">Parallel tracks downloading at once (1 - 10). Current: {{ currentThreads }}</p>
      </div>
      <div class="flex items-center gap-1.5 p-1 bg-gray-100 dark:bg-surface-highlight/70 rounded-lg border border-gray-200 dark:border-gray-700">
        <button
          v-for="threads in THREAD_OPTIONS"
          :key="threads"
          type="button"
          :class="[
            'px-3.5 py-1.5 text-xs font-semibold rounded-md transition-all cursor-pointer',
            currentThreads === threads
              ? 'bg-primary text-on-accent shadow-sm'
              : 'text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-white hover:bg-white/50 dark:hover:bg-white/10'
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

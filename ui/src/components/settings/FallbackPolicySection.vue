<template>
  <section class="space-y-4" data-testid="fallback-policy-section">
    <div class="pb-2 border-b border-gray-200 dark:border-border-dark">
      <h3 class="text-lg font-semibold text-gray-900 dark:text-white">Service & Quality Fallback Policy</h3>
      <p class="text-xs text-text-secondary mt-0.5">What to do when the requested source track or quality is unavailable</p>
    </div>

    <div class="p-5 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark space-y-2">
      <label for="fallback-action-select" class="block text-sm font-medium text-gray-700 dark:text-gray-300">When the primary source is unavailable</label>
      <select
        id="fallback-action-select"
        v-model="downloadSettings.folderSettings.fallback_action"
        data-testid="fallback-action-select"
        class="w-full px-3.5 py-2.5 bg-gray-50 dark:bg-surface-highlight/50 border border-gray-300 dark:border-gray-600 rounded-lg text-gray-900 dark:text-white text-sm focus:ring-2 focus:ring-primary focus:border-transparent outline-none cursor-pointer"
        @change="onChange"
      >
        <option value="try_next">Try the next available service or a lower quality (fallback enabled)</option>
        <option value="skip">Skip the track (strict source and quality only)</option>
      </select>
    </div>
  </section>
</template>

<script setup lang="ts">
import { onMounted } from 'vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'

const downloadSettings = useDownloadSettings()

async function onChange() {
  await downloadSettings.updateFallbackAction(downloadSettings.folderSettings.fallback_action)
}

onMounted(() => {
  void downloadSettings.loadSettings()
})
</script>

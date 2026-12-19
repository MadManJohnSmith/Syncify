<template>
  <section class="space-y-4" data-testid="fallback-policy-section">
    <div class="pb-2 border-b border-line">
      <h3 class="text-lg font-semibold text-ink">Service & Quality Fallback Policy</h3>
      <p class="text-xs text-ink-2 mt-0.5">What to do when the requested source track or quality is unavailable</p>
    </div>

    <div class="p-5 rounded-xl border border-line bg-surface space-y-2">
      <label for="fallback-action-select" class="block text-sm font-medium text-ink">When the primary source is unavailable</label>
      <select
        id="fallback-action-select"
        v-model="downloadSettings.folderSettings.fallback_action"
        data-testid="fallback-action-select"
        class="w-full px-3 py-2.5 bg-shell border border-line rounded-lg text-ink text-sm focus:ring-2 focus:ring-accent focus:border-transparent outline-none cursor-pointer"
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

<template>
  <section class="space-y-4" data-testid="quality-preset-section">
    <div class="pb-2 border-b border-gray-200 dark:border-border-dark">
      <h3 class="text-lg font-semibold text-gray-900 dark:text-white">Per-service quality presets</h3>
      <p class="text-xs text-text-secondary mt-0.5">Apply one quality ceiling to every connected service at once. The per-service caps below stay editable one by one.</p>
    </div>

    <div class="p-5 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark space-y-4">
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <div>
          <label for="quality-preset-select" class="block text-xs font-medium text-gray-600 dark:text-gray-400 mb-1.5">Max Quality Target</label>
          <select
            id="quality-preset-select"
            v-model="selectedQuality"
            data-testid="quality-preset-select"
            class="w-full px-3 py-2 bg-gray-50 dark:bg-surface-highlight/50 border border-gray-300 dark:border-gray-600 rounded-lg text-gray-900 dark:text-white text-sm focus:ring-2 focus:ring-primary focus:border-transparent outline-none cursor-pointer"
          >
            <option value="inherit">Inherit the global ceiling</option>
            <option value="hires">Hi-Res Lossless (24-bit / 96kHz+ FLAC)</option>
            <option value="lossless">Lossless CD Quality (16-bit / 44.1kHz FLAC)</option>
            <option value="high">High Quality (320 kbps MP3 / AAC)</option>
          </select>
        </div>
      </div>
      <div class="flex items-center justify-between">
        <p class="text-xs text-text-secondary">
          Respects each service's capabilities. For a hard cap on the entire download queue, use the global ceiling above.
        </p>
        <button
          type="button"
          class="px-3.5 py-1.5 bg-primary hover:bg-primary-hover text-on-accent rounded-lg text-xs font-medium shadow-sm flex items-center gap-1.5 transition-all cursor-pointer whitespace-nowrap ml-4"
          @click="applyPreset"
        >
          <span class="material-symbols-outlined text-[16px]">done_all</span>
          Apply to services
        </button>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { ref, watch } from 'vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { normalizeServiceQuality } from '@/api/settings'
import { useToast, confirm } from '@/composables/useToast'

const downloadSettings = useDownloadSettings()
const toast = useToast()

const selectedQuality = ref('inherit')

// El selector arranca en el techo que ya tiene Qobuz (referencia del preset) y
// no vuelve a pisar la elección del usuario cuando se recargan las preferencias.
let seeded = false
watch(
  () => downloadSettings.qualityPreferences.value,
  (prefs) => {
    if (seeded || prefs.length === 0) return
    const reference = downloadSettings.getQualityForService('qobuz') || prefs[0]
    if (reference) {
      selectedQuality.value = normalizeServiceQuality(reference.max_quality)
      seeded = true
    }
  },
  { immediate: true, deep: true },
)

async function applyPreset() {
  const confirmed = await confirm(
    `Apply the ${selectedQuality.value} preset to all connected services? Quality preferences will be updated within each service's limits.`,
    { title: 'Apply Quality Preset', variant: 'warning' },
  )
  if (!confirmed) return
  // El formato no se ofrece: el worker entrega el del proveedor. Se conserva
  // el valor existente de cada servicio en vez de sobrescribirlo.
  await downloadSettings.updateGlobalQuality(selectedQuality.value)
  toast.success('Preset applied', `Set ${selectedQuality.value} for connected services`)
}
</script>

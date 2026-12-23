<template>
  <section class="space-y-4" data-testid="quality-preset-section">
    <div class="pb-2 border-b border-line">
      <h3 class="text-lg font-semibold text-ink">Per-service quality presets</h3>
      <p class="text-xs text-ink-2 mt-0.5">Apply one quality ceiling to every connected service at once. The per-service caps below stay editable one by one.</p>
    </div>

    <div class="p-5 rounded-xl border border-line bg-surface space-y-4">
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <div>
          <label for="quality-preset-select" class="block text-xs font-medium text-ink-2 mb-2">Max Quality Target</label>
          <select
            id="quality-preset-select"
            v-model="selectedQuality"
            data-testid="quality-preset-select"
            class="w-full px-3 py-2 bg-shell border border-line rounded-lg text-ink text-sm focus:ring-2 focus:ring-accent focus:border-transparent outline-none cursor-pointer"
          >
            <option value="inherit">Inherit the global ceiling</option>
            <option v-for="tier in QUALITY_TIER_OPTIONS" :key="tier.value" :value="tier.value">{{ tier.text }}</option>
          </select>
        </div>
      </div>
      <div class="flex items-center justify-between">
        <p class="text-xs text-ink-2">
          Respects each service's capabilities. For a hard cap on the entire download queue, use the global ceiling above.
        </p>
        <button
          type="button"
          class="min-h-8 px-4 py-2 bg-accent hover:bg-accent-hover text-on-accent rounded-lg text-xs font-medium shadow-sm flex items-center gap-2 transition-all cursor-pointer whitespace-nowrap ml-4"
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
import { QUALITY_TIERS } from '@/utils/downloadQuality'
// C-11: textos de la tabla única de niveles.
const QUALITY_TIER_OPTIONS = (['hires', 'lossless', 'high'] as const).map(value => ({ value, text: `${QUALITY_TIERS[value].long} (${QUALITY_TIERS[value].spec})` }))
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

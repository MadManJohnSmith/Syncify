<template>
  <div class="space-y-8 animate-in fade-in duration-300">
    <!-- Global download ceiling (AQ-01, FS-02) -->
    <section class="space-y-4">
      <div class="pb-2 border-b border-line">
        <h3 class="text-lg font-semibold text-ink flex items-center gap-2">
          <span class="material-symbols-outlined text-accent-ink text-[22px]">vertical_align_top</span>
          Global maximum quality
        </h3>
        <p class="text-xs text-ink-2 mt-0.5">Strict limit for every download: effective quality is min(global ceiling, service limit)</p>
      </div>

      <div class="p-5 rounded-xl border border-line bg-surface space-y-4">
        <div>
          <label :for="`${formId}-ceiling`" class="block text-sm font-medium text-ink mb-2">Effective download ceiling</label>
          <div class="relative sm:max-w-md">
            <select
              :id="`${formId}-ceiling`"
              v-model="globalCeiling"
              @change="handleGlobalCeilingChange"
              data-testid="global-max-quality-select"
              class="w-full px-3 py-2.5 bg-lowest border border-line rounded-lg text-ink text-sm focus:ring-2 focus:ring-accent focus:border-transparent outline-none appearance-none cursor-pointer"
            >
              <option value="any">No ceiling (default)</option>
              <option v-for="tier in QUALITY_TIER_OPTIONS" :key="tier.value" :value="tier.value">{{ tier.text }}</option>
            </select>
            <div class="absolute inset-y-0 right-0 flex items-center px-2 pointer-events-none text-ink-3">
              <span class="material-symbols-outlined text-[18px]">expand_more</span>
            </div>
          </div>
          <p class="text-xs text-ink-2 mt-2">
            Applies a strict limit to all downloads: no track will request a higher quality than selected here, regardless of per-service settings or account tier.
          </p>
        </div>

        <div
          :class="[
            'p-3 rounded-lg border text-xs',
            globalCeiling !== 'any'
              ? 'bg-warn/10 border-warn/30 text-ink'
              : 'bg-shell border-line text-ink-2'
          ]"
        >
          <span v-if="globalCeiling === 'lossless'" data-testid="effective-ceiling-text">
            With a <strong>lossless</strong> ceiling, no download requests 24-bit: Qobuz receives only format_id 6 and Tidal the LOSSLESS parameter (even when a master is available).
          </span>
          <span v-else-if="globalCeiling === 'high'" data-testid="effective-ceiling-text">
            With a <strong>high</strong> ceiling, all downloads use the 320 kbps tier (Qobuz format_id 5 / Tidal AAC HIGH).
          </span>
          <span v-else-if="globalCeiling === 'hires'" data-testid="effective-ceiling-text">
            <strong>Hi-res</strong> ceiling: 24-bit is allowed; each service also respects its own quality limit if stricter.
          </span>
          <span v-else data-testid="effective-ceiling-text">
            No ceiling active. Each service downloads at its configured quality (or the maximum allowed by the connected account).
          </span>
        </div>
      </div>
    </section>

    <QualityPresetSection />

    <section class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Quality Caps (Per Service)</h3>
      <p class="text-sm text-ink-2">Set the maximum quality each streaming service may request. The delivered format is decided by the provider and the file itself, never by a preference the worker ignores.</p>
      
      <div v-if="downloadSettings.isLoading.value" class="flex items-center gap-2 text-ink-2 py-4">
        <span class="material-symbols-outlined animate-spin text-[18px]">progress_activity</span>
        <span class="text-sm">Loading quality preferences...</span>
      </div>
      
      <div v-else class="space-y-4">
        <div v-for="pref in downloadSettings.qualityPreferences.value" :key="pref.service_name" class="p-4 bg-surface rounded-xl border border-line">
          <div class="flex items-center justify-between mb-3">
            <h4 class="font-medium text-ink">{{ formatServiceName(pref.service_name) }}</h4>
            <AppBadge :tone="normalizeServiceQuality(pref.max_quality) === 'hires' ? 'gold' : 'neutral'">{{ normalizeServiceQuality(pref.max_quality) }}</AppBadge>
          </div>
          <div class="grid grid-cols-1 gap-4">
            <div>
              <label :for="`${formId}-service-${pref.service_name}`" class="block text-xs font-medium text-ink-2 mb-1">Max Quality</label>
              <select 
                :id="`${formId}-service-${pref.service_name}`"
                :value="normalizeServiceQuality(pref.max_quality)"
                @change="handleQualityChange(pref.service_name, getEventValue($event), pref.preferred_format, $event, normalizeServiceQuality(pref.max_quality))"
                class="w-full px-3 py-2 bg-lowest border border-line rounded-lg text-ink text-sm focus:ring-2 focus:ring-accent outline-none transition-all"
              >
                <!-- AQ-05: options come from services.max_quality via
                     get_available_qualities_for_service, not from a fixed list:
                     this way a service can never be asked for more than it offers. -->
                <option
                  v-for="q in qualityOptionsFor(pref)"
                  :key="q.value"
                  :value="q.value"
                >{{ q.label }}</option>
              </select>
            </div>
          </div>
        </div>
      </div>
    </section>

    <FallbackPolicySection />
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { useToast } from '@/composables/useToast'
import { QUALITY_TIERS } from '@/utils/downloadQuality'
import AppBadge from '@/components/ui/AppBadge.vue'
import { useRefreshOnReactivate } from '@/composables/useRefreshOnReactivate'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import QualityPresetSection from '@/components/settings/QualityPresetSection.vue'
import FallbackPolicySection from '@/components/settings/FallbackPolicySection.vue'
import { nextFormId } from '@/utils/formId'

const formId = nextFormId('settings-quality')
import {
  getGlobalMaxQuality,
  setGlobalMaxQuality,
  getAvailableQualitiesForService,
  normalizeServiceQuality,
  WORKER_QUALITY_TIERS,
  type GlobalMaxQuality,
} from '@/api/settings'
import { trackSave } from '@/api/saveStatus'

const downloadSettings = useDownloadSettings()

// Global download quality ceiling (AQ-01, FS-02)
const toast = useToast()
const globalCeiling = ref<GlobalMaxQuality>('any')

// AQ-05: qualities each service declares in services.max_quality.
const availableQualities = ref<Record<string, { value: string; label: string }[]>>({})

// C-11: nombres de la tabla única de niveles.
const QUALITY_LABELS: Record<string, string> = {
  inherit: 'Inherit global ceiling',
  hires: `${QUALITY_TIERS.hires.long} (${QUALITY_TIERS.hires.spec})`,
  lossless: `${QUALITY_TIERS.lossless.long} (${QUALITY_TIERS.lossless.spec})`,
  high: `${QUALITY_TIERS.high.long} (${QUALITY_TIERS.high.spec})`,
}
const QUALITY_TIER_OPTIONS = (['hires', 'lossless', 'high'] as const).map(value => ({ value, text: `Max. ${QUALITY_TIERS[value].long} (${QUALITY_TIERS[value].spec})` }))

/**
 * Options of a service selector. If the backend capability lookup failed, the
 * fallback is still the canonical interpretation of the persisted value — never
 * the raw alias, which would offer a tier the worker reinterprets.
 */
function qualityOptionsFor(pref: { service_name: string; max_quality: string }): { value: string; label: string }[] {
  const loaded = availableQualities.value[pref.service_name]
  if (loaded && loaded.length > 0) return loaded
  const value = normalizeServiceQuality(pref.max_quality)
  return [{ value, label: QUALITY_LABELS[value] ?? value }]
}

async function loadAvailableQualities(serviceNames: string[]) {
  const result: Record<string, { value: string; label: string }[]> = {}
  await Promise.all(
    serviceNames.map(async (name) => {
      try {
        const raw = await getAvailableQualitiesForService(name)
        if (Array.isArray(raw) && raw.length > 0) {
          // Solo se ofrece lo que el worker ejecuta: inherit (delega en el
          // techo global) y los tres techos reales. Cualquier alias heredado
          // se pliega al valor canónico; lo desconocido no se pinta.
          const workerValues = new Set<string>(WORKER_QUALITY_TIERS)
          const persisted = normalizeServiceQuality(downloadSettings.getQualityForService(name)?.max_quality)
          const offered = new Set(raw.filter((q: string) => workerValues.has(q)))
          offered.add(persisted)
          result[name] = [...offered].map((q: string) => ({
            value: q,
            label: QUALITY_LABELS[q] ?? q,
          }))
        }
      } catch {
        // No backend data: falls back to the full list.
      }
    })
  )
  availableQualities.value = result
}

// Los niveles disponibles dependen de las cuentas conectadas, que cambian fuera.
useRefreshOnReactivate(async () => {
  globalCeiling.value = await getGlobalMaxQuality().catch(() => globalCeiling.value)
  savedGlobalCeiling = globalCeiling.value
  await loadAvailableQualities(downloadSettings.qualityPreferences.value.map(p => p.service_name))
})

onMounted(async () => {
  if (downloadSettings.qualityPreferences.value.length === 0) {
    console.log('[SettingsQuality] State empty, loading from backend...')
    await downloadSettings.loadSettings()
  }
  globalCeiling.value = await getGlobalMaxQuality().catch(() => 'any' as GlobalMaxQuality)
  savedGlobalCeiling = globalCeiling.value
  // AQ-05: limit each selector to what the service actually offers.
  await loadAvailableQualities(
    downloadSettings.qualityPreferences.value.map(p => p.service_name)
  )
})

// D-14: si guardar falla, el selector vuelve al valor guardado y se avisa;
// antes quedaba mostrando un valor que no se había guardado.
let savedGlobalCeiling: GlobalMaxQuality = 'any'
async function handleGlobalCeilingChange() {
  try {
    await trackSave(setGlobalMaxQuality(globalCeiling.value))
    savedGlobalCeiling = globalCeiling.value
  } catch (err) {
    console.error('Failed to save global max quality:', err)
    globalCeiling.value = savedGlobalCeiling
    toast.error('Could not save the download ceiling', String(err))
  }
}

// Helper for template events
const getEventValue = (e: Event) => (e.target as HTMLSelectElement).value;

// Format service name for display
function formatServiceName(name: string): string {
  const mapping: Record<string, string> = {
    'spotify': 'Spotify',
    'qobuz': 'Qobuz',
    'tidal': 'Tidal',
    'deezer': 'Deezer',
    'soundcloud': 'SoundCloud',
    'apple_music': 'Apple Music',
  }
  return mapping[name.toLowerCase()] || name
}

// Update quality preference for a service
async function updateQuality(
  serviceName: string, 
  maxQuality: string, 
  preferredFormat: string
) {
  const existing = downloadSettings.getQualityForService(serviceName)
  // CRITICAL: Ensure we pass all 5 parameters required by updateQualityForService
  await trackSave(downloadSettings.updateQualityForService(
    serviceName,
    maxQuality,
    preferredFormat,
    existing?.fallback_quality || 'high',
    existing?.fallback_format || 'mp3'
  ))
}

// Handle quality change from UI
async function handleQualityChange(serviceName: string, maxQuality: string, preferredFormat: string, event?: Event, previous?: string) {
  try {
    await updateQuality(serviceName, maxQuality, preferredFormat)
  } catch (e) {
    console.error(`[SettingsQuality] Failed to update quality for ${serviceName}:`, e)
    // D-14: el selector vuelve a lo guardado.
    const target = event?.target as HTMLSelectElement | undefined
    if (target && previous !== undefined) target.value = previous
    toast.error(`Could not save the quality for ${formatServiceName(serviceName)}`, String(e))
  }
}
</script>

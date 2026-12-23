<template>
  <div class="space-y-8 animate-in fade-in duration-300">
    <!-- SB00 (#196): los valores iniciales del composable son esqueleto de
         carga; nada se renderiza hasta que el backend responde. -->
    <div v-if="syncSettings.isLoading.value" class="flex items-center gap-2 text-ink-2 py-4">
      <span class="animate-spin rounded-full h-4 w-4 border-2 border-accent border-t-transparent"></span>
      Loading sync settings…
    </div>
    <template v-else>
    <section class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Per-Service Sync Settings</h3>
      <div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4">
         <div v-for="service in syncServicesList" :key="service.key" class="p-4 rounded-xl border border-line bg-surface">
            <h4 class="font-medium text-ink mb-3">{{ service.label }}</h4>
            <div class="space-y-2">
               <label class="flex items-center gap-2 text-xs text-ink-2">
                 <input type="checkbox" v-model="syncSettings.settings[service.key].syncFavorites" @change="syncSettings.updateServiceSettings(service.key)" class="rounded text-accent accent-accent focus:ring-accent bg-elevated border-transparent">
                 Sync favorites
               </label>
               <label class="flex items-center gap-2 text-xs text-ink-2">
                 <input type="checkbox" v-model="syncSettings.settings[service.key].syncPlaylists" @change="syncSettings.updateServiceSettings(service.key)" class="rounded text-accent accent-accent focus:ring-accent bg-elevated border-transparent">
                 Sync playlists
               </label>
               <label class="flex items-center gap-2 text-xs text-ink-2">
                 <input type="checkbox" v-model="syncSettings.settings[service.key].syncSavedAlbums" @change="syncSettings.updateServiceSettings(service.key)" class="rounded text-accent accent-accent focus:ring-accent bg-elevated border-transparent">
                 Sync saved albums
               </label>
            </div>
         </div>
      </div>
    </section>

<section class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Download Scheduling</h3>

      <DownloadConcurrencySection />

      <div class="flex items-center justify-between gap-4 p-4 bg-shell border border-line rounded-lg">
        <label for="rate-limit-delay" class="font-medium text-ink">Delay between downloads (ms)</label>
        <input
          id="rate-limit-delay"
          type="number"
          v-model.number="syncSettings.globalSettings.rateLimitDelayMs"
          @change="saveRateLimitDelay"
          min="0" max="5000" step="100"
          class="w-20 px-2 py-1 bg-surface border border-line rounded text-sm text-ink"
        >
      </div>
      <p v-if="delayError" data-testid="rate-limit-delay-error" role="alert" class="text-xs text-error">{{ delayError }}</p>
    </section>

    <!-- #464: estado del scheduler de #455. Solo lectura + pausa manual; el
         toggle global de auto-sync y el intervalo siguen fuera de esta vista. -->
    <section class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Automatic Sync</h3>

      <div class="flex items-center justify-between gap-4 p-4 bg-shell border border-line rounded-lg">
        <div>
          <p class="font-medium text-ink">Scheduler status</p>
          <p data-testid="scheduler-status" class="text-xs text-ink-2">
            {{ schedulerStatusLabel }}
          </p>
        </div>
        <button
          type="button"
          data-testid="scheduler-toggle"
          :disabled="schedulerLoading || schedulerPending || !scheduler"
          class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg border border-line bg-surface text-ink hover:bg-elevated disabled:opacity-50 disabled:cursor-not-allowed"
          @click="toggleSchedulerPause"
        >
          {{ schedulerUserPaused ? 'Resume automatic sync' : 'Pause automatic sync' }}
        </button>
      </div>

      <p
        v-if="schedulerError"
        data-testid="scheduler-error"
        role="alert"
        class="text-xs text-error"
      >
        {{ schedulerError }}
      </p>

      <div v-if="schedulerLoading && !scheduler" class="flex items-center gap-2 text-ink-2 py-2 text-xs">
        <span class="animate-spin rounded-full h-4 w-4 border-2 border-accent border-t-transparent"></span>
        Loading scheduler state…
      </div>
      <ul v-else-if="scheduler && scheduler.accounts.length" class="space-y-2">
        <li
          v-for="account in scheduler.accounts"
          :key="account.account_id"
          data-testid="scheduler-account"
          class="flex items-center justify-between gap-4 p-3 rounded-lg border border-line bg-surface"
        >
          <div>
            <p class="text-sm font-medium text-ink">
              {{ account.display_name || account.service }}
            </p>
            <p class="text-xs text-ink-2">
              {{ account.service }} · account {{ account.account_id }}
              <span v-if="account.consecutive_failures > 0"> · retry {{ account.consecutive_failures }}</span>
            </p>
          </div>
          <div class="text-right">
            <p class="text-xs text-ink-2">Next turn</p>
            <time
              data-testid="scheduler-next-run"
              :datetime="account.next_run ?? undefined"
              :title="account.next_run ?? undefined"
              class="text-sm font-medium text-ink"
            >
              {{ formatNextRun(account.next_run) }}
            </time>
          </div>
        </li>
      </ul>
      <p v-else class="text-xs text-ink-2">
        No accounts are scheduled yet.
      </p>
    </section>
    </template>
  </div>
</template>

<script setup lang="ts">
import { parseSqliteUtc } from '@/utils/statusTelemetry'
import { computed, onMounted, ref } from 'vue'
import { useRefreshOnReactivate } from '@/composables/useRefreshOnReactivate'
import { useSyncSettings } from '@/composables/useSyncSettings'
import DownloadConcurrencySection from '@/components/settings/DownloadConcurrencySection.vue'
import { syncSchedulerApi } from '@/api/syncScheduler'
import { reportSaveError } from '@/api/saveStatus'
import type {
  SyncSchedulerPauseCause,
  SyncSchedulerState,
} from '@/api/types/syncScheduler'

const syncSettings = useSyncSettings()

const delayError = ref<string | null>(null)

async function saveRateLimitDelay() {
  const value = syncSettings.globalSettings.rateLimitDelayMs
  // `v-model.number` deja una cadena si el campo queda vacío.
  if (typeof value !== 'number' || !Number.isInteger(value) || value < 0 || value > 5000) {
    delayError.value = 'The delay must be a whole number between 0 and 5000 ms.'
    reportSaveError(delayError.value)
    return
  }
  delayError.value = null
  await syncSettings.saveGlobalSettings().catch(() => {})
}

// #464: la vista solo consume el estado del scheduler por el wrapper; nunca
// llama a `invoke`.
const scheduler = ref<SyncSchedulerState | null>(null)
const schedulerLoading = ref(true)
const schedulerPending = ref(false)
const schedulerError = ref<string | null>(null)

const PAUSE_CAUSE_LABELS: Record<SyncSchedulerPauseCause, string> = {
  user_paused: 'Paused by you',
  auto_sync_disabled: 'Automatic sync is off',
  offline: 'Waiting for a network connection',
  environment_paused: 'Paused by system conditions',
}

const schedulerUserPaused = computed(
  () => scheduler.value?.pause_cause === 'user_paused',
)

const schedulerStatusLabel = computed(() => {
  if (!scheduler.value) {
    return schedulerLoading.value ? 'Loading scheduler state…' : 'Scheduler state unavailable'
  }
  if (!scheduler.value.paused) return 'Running'
  return scheduler.value.pause_cause
    ? PAUSE_CAUSE_LABELS[scheduler.value.pause_cause]
    : 'Paused'
})

function describeError(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

function formatNextRun(nextRun: string | null): string {
  if (!nextRun) return 'Not scheduled'
  const date = parseSqliteUtc(nextRun)
  if (!date) return 'Not scheduled'
  return date.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })
}

async function loadSchedulerState() {
  schedulerLoading.value = true
  schedulerError.value = null
  try {
    scheduler.value = await syncSchedulerApi.getSyncSchedulerState()
  } catch (err) {
    schedulerError.value = `Could not load scheduler state: ${describeError(err)}`
  } finally {
    schedulerLoading.value = false
  }
}

async function toggleSchedulerPause() {
  if (!scheduler.value || schedulerPending.value) return
  schedulerPending.value = true
  schedulerError.value = null
  try {
    // El comando devuelve el estado ya actualizado: la pausa se refleja sin
    // esperar el tick de 30 s del scheduler.
    scheduler.value = schedulerUserPaused.value
      ? await syncSchedulerApi.resumeAutoSync()
      : await syncSchedulerApi.pauseAutoSync()
  } catch (err) {
    schedulerError.value = `Could not update automatic sync: ${describeError(err)}`
  } finally {
    schedulerPending.value = false
  }
}

// Service list for sync settings UI
const syncServicesList = [
  { key: 'spotify' as const, label: 'Spotify' },
  { key: 'qobuz' as const, label: 'Qobuz' },
  { key: 'tidal' as const, label: 'Tidal' },
  { key: 'deezer' as const, label: 'Deezer' },
  { key: 'soundcloud' as const, label: 'SoundCloud' },
  { key: 'apple_music' as const, label: 'Apple Music' },
]

// Pausas, próxima corrida y errores del scheduler avanzan con la vista oculta.
useRefreshOnReactivate(loadSchedulerState)

onMounted(async () => {
  // El estado del scheduler no bloquea los ajustes por servicio: se carga en
  // paralelo y la sección se pinta cuando llega.
  void loadSchedulerState()
  try {
    await syncSettings.loadSettings()
  } catch (err) {
    console.error('Failed to load sync settings in isolated component:', err)
  }
})
</script>

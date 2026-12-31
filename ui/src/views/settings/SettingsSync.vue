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
                 <input type="checkbox" :checked="syncSettings.settings[service.key].syncFavorites" @change="setServiceFlag(service.key, 'syncFavorites', $event)" class="rounded text-accent accent-accent focus:ring-accent bg-elevated border-transparent">
                 Sync favorites
               </label>
               <label class="flex items-center gap-2 text-xs text-ink-2">
                 <input type="checkbox" :checked="syncSettings.settings[service.key].syncPlaylists" @change="setServiceFlag(service.key, 'syncPlaylists', $event)" class="rounded text-accent accent-accent focus:ring-accent bg-elevated border-transparent">
                 Sync playlists
               </label>
               <label class="flex items-center gap-2 text-xs text-ink-2">
                 <input type="checkbox" :checked="syncSettings.settings[service.key].syncSavedAlbums" @change="setServiceFlag(service.key, 'syncSavedAlbums', $event)" class="rounded text-accent accent-accent focus:ring-accent bg-elevated border-transparent">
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

    <!-- #464: estado del scheduler de #455 y pausa manual. S-05: el
         interruptor general y las pausas por red o batería se guardan aquí;
         el intervalo es de cada cuenta (Accounts › Sync profile). -->
    <section class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Automatic Sync</h3>

      <BaseToggle
        data-testid="auto-sync-enabled"
        title="Automatic sync"
        subtitle="Sync each account on its own interval in the background. Due accounts also sync when Syncify starts."
        :disabled="globalSaving"
        :checked="syncSettings.globalSettings.autoSyncEnabled"
        @click="setGlobalFlag('autoSyncEnabled')"
      />
      <BaseToggle
        data-testid="pause-on-metered"
        title="Pause on metered networks"
        subtitle="Hold automatic sync while the connection is marked as metered"
        :disabled="globalSaving || !syncSettings.globalSettings.autoSyncEnabled"
        :checked="syncSettings.globalSettings.pauseOnMetered"
        @click="setGlobalFlag('pauseOnMetered')"
      />
      <BaseToggle
        data-testid="pause-on-low-battery"
        title="Pause on low battery"
        subtitle="Hold automatic sync while the laptop runs low on battery"
        :disabled="globalSaving || !syncSettings.globalSettings.autoSyncEnabled"
        :checked="syncSettings.globalSettings.pauseOnLowBattery"
        @click="setGlobalFlag('pauseOnLowBattery')"
      />
      <p class="text-xs text-ink-2">
        How often each account syncs, and whether it takes part, is set per account in
        <RouterLink to="/accounts" class="text-accent-ink underline">Accounts</RouterLink> › account › Sync profile.
      </p>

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
          class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg border border-line-control bg-surface text-ink hover:bg-elevated disabled:opacity-50 disabled:cursor-not-allowed"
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
      <template v-else-if="scheduler">
        <p
          v-if="!scheduler.accounts.length && !scheduler.templates.length"
          data-testid="scheduler-empty"
          class="text-xs text-ink-2"
        >
          No accounts or playlist syncs are scheduled yet.
        </p>

        <div v-if="scheduler.accounts.length" class="space-y-2">
          <p class="text-xs font-medium text-ink-2">Account Sync Schedules</p>
          <ul class="space-y-2">
            <li
              v-for="account in scheduler.accounts"
              :key="account.account_id"
              data-testid="scheduler-account"
              class="flex items-center justify-between gap-4 p-3 rounded-lg border border-line bg-surface"
            >
              <div>
                <p class="text-sm font-medium text-ink">
                  {{ account.display_name || formatServiceName(account.service) }}
                </p>
                <p class="text-xs text-ink-2">
                  {{ formatServiceName(account.service) }}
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
        </div>

        <div v-if="scheduler.templates.length" class="space-y-2 pt-2">
          <p class="text-xs font-medium text-ink-2">Scheduled Playlist Syncs</p>
          <ul class="space-y-2">
            <li
              v-for="template in scheduler.templates"
              :key="template.template_id"
              data-testid="scheduler-template"
              class="p-3 rounded-lg border border-line bg-surface space-y-2.5"
            >
              <div class="flex flex-wrap items-start justify-between gap-3">
                <div class="min-w-0 flex-1">
                  <p class="text-sm font-medium text-ink">
                    {{ template.name }}
                  </p>
                  <p class="text-xs text-ink-2">
                    {{ formatServiceName(template.source_service) }} → {{ formatServiceName(template.destination_service) }}
                    <span v-if="isTemplatePaused(template)" data-testid="scheduler-template-paused"> · Paused</span>
                    <span v-if="template.consecutive_failures > 0" data-testid="scheduler-template-retries">
                      · {{ template.consecutive_failures === 1 ? '1 failed attempt' : `${template.consecutive_failures} failed attempts` }}
                    </span>
                  </p>
                  <p
                    v-if="template.last_failure"
                    data-testid="scheduler-template-failure"
                    :class="['text-xs mt-1', template.needs_reauth ? 'text-error' : 'text-warn']"
                  >
                    {{ formatTemplateFailure(template.last_failure) }}
                  </p>
                </div>
                <div class="text-right shrink-0">
                  <p class="text-xs text-ink-2">Next run</p>
                  <time
                    data-testid="scheduler-template-next-run"
                    :datetime="template.next_run ?? undefined"
                    :title="template.next_run ?? undefined"
                    class="text-sm font-medium text-ink"
                  >
                    {{ isTemplatePaused(template) ? 'Paused' : formatNextRun(template.next_run) }}
                  </time>
                </div>
              </div>

              <div class="flex flex-wrap items-center gap-2 pt-1 border-t border-line/60">
                <RouterLink
                  v-if="template.needs_reauth"
                  to="/accounts"
                  data-testid="scheduler-template-reconnect"
                  :aria-label="formatActionLabel('Reconnect in Accounts', template.name)"
                  class="inline-flex items-center min-h-8 px-3 py-1 text-xs font-medium rounded-lg bg-accent text-on-accent"
                >
                  Reconnect in Accounts
                </RouterLink>
                <button
                  type="button"
                  data-testid="scheduler-template-run"
                  :disabled="isTemplateBusy(template.template_id)"
                  :aria-label="formatActionLabel(runTemplateLabel(template), template.name)"
                  class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg border border-line-control bg-shell text-ink hover:bg-elevated disabled:opacity-50 disabled:cursor-not-allowed"
                  @click="runTemplateNow(template)"
                >
                  {{ runTemplateLabel(template) }}
                </button>
                <button
                  type="button"
                  data-testid="scheduler-template-toggle"
                  :disabled="isTemplateBusy(template.template_id)"
                  :aria-label="formatActionLabel(toggleTemplateLabel(template), template.name)"
                  class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg border border-line-control bg-shell text-ink hover:bg-elevated disabled:opacity-50 disabled:cursor-not-allowed"
                  @click="toggleTemplateSchedule(template)"
                >
                  {{ toggleTemplateLabel(template) }}
                </button>
                <RouterLink
                  :to="{ path: '/migration', query: { editTemplate: String(template.template_id) } }"
                  data-testid="scheduler-template-edit"
                  :aria-label="formatActionLabel('Edit in Migration', template.name)"
                  class="inline-flex items-center min-h-8 px-3 py-1 text-xs font-medium rounded-lg border border-line bg-shell text-ink hover:bg-elevated"
                >
                  Edit in Migration
                </RouterLink>
                <button
                  type="button"
                  data-testid="scheduler-template-delete"
                  :disabled="isTemplateBusy(template.template_id)"
                  :aria-label="formatActionLabel('Delete', template.name)"
                  class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg border border-line-control bg-shell text-error hover:bg-elevated disabled:opacity-50 disabled:cursor-not-allowed"
                  @click="deleteScheduledTemplate(template)"
                >
                  Delete
                </button>
              </div>
            </li>
          </ul>
        </div>
      </template>
    </section>
    </template>
  </div>
</template>

<script setup lang="ts">
import { parseSqliteUtc } from '@/utils/statusTelemetry'
import { formatActionLabel } from '@/utils/actionLabel'
import { computed, onMounted, ref } from 'vue'
import { useRefreshOnReactivate } from '@/composables/useRefreshOnReactivate'
import { useSyncSettings } from '@/composables/useSyncSettings'
import DownloadConcurrencySection from '@/components/settings/DownloadConcurrencySection.vue'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import { STREAMING_SERVICE_IDS, formatServiceName } from '@/utils/serviceMetadata'
import { syncSchedulerApi } from '@/api/syncScheduler'
import { migrationApi } from '@/api/migration'
import { reportSaveError } from '@/api/saveStatus'
import { formatActionError } from '@/composables/useActionError'
import { confirm } from '@/composables/useToast'
import type {
  SyncSchedulerPauseCause,
  SyncSchedulerState,
  SyncSchedulerTemplate,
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

// S-05: interruptores globales. Si el guardado falla, se vuelve al valor
// anterior (S-14) y el error sale en la cabecera.
const globalSaving = ref(false)
async function setGlobalFlag(key: 'autoSyncEnabled' | 'pauseOnMetered' | 'pauseOnLowBattery') {
  if (globalSaving.value) return
  const previous = syncSettings.globalSettings[key]
  syncSettings.globalSettings[key] = !previous
  globalSaving.value = true
  try {
    await syncSettings.saveGlobalSettings()
    if (key === 'autoSyncEnabled') await loadSchedulerState()
  } catch (err) {
    syncSettings.globalSettings[key] = previous
    reportSaveError(`Could not save automatic sync: ${formatActionError(err)}`)
  } finally {
    globalSaving.value = false
  }
}

// S-14: la casilla por servicio solo cambia cuando el guardado sale bien.
type ServiceFlag = 'syncFavorites' | 'syncPlaylists' | 'syncSavedAlbums'
async function setServiceFlag(service: string, flag: ServiceFlag, event: Event) {
  const input = event.target as HTMLInputElement
  const settings = syncSettings.settings[service as keyof typeof syncSettings.settings]
  const previous = settings[flag]
  settings[flag] = input.checked
  try {
    await syncSettings.updateServiceSettings(service)
  } catch (err) {
    settings[flag] = previous
    input.checked = previous
    reportSaveError(`Could not save sync settings: ${formatActionError(err)}`)
  }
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

const TEMPLATE_FAILURE_LABELS: Record<string, string> = {
  auth_expired: 'Session expired. Reconnect the account to resume sync.',
  provider_unavailable: 'Service temporarily unavailable. Syncify will retry automatically.',
  network: 'Network connection failed. Syncify will retry when connection returns.',
  permanent: 'Sync could not be completed. Review the preset configuration or try again.',
}

const templatePendingAction = ref<Record<number, 'run' | 'toggle' | 'delete' | undefined>>({})

function runTemplateLabel(template: { template_id: number }): string {
  return templatePendingAction.value[template.template_id] === 'run' ? 'Running…' : 'Run now'
}

function toggleTemplateLabel(template: Parameters<typeof isTemplatePaused>[0]): string {
  return isTemplatePaused(template) ? 'Resume' : 'Pause'
}

function formatTemplateFailure(code: string | null): string {
  if (!code) return ''
  return (
    TEMPLATE_FAILURE_LABELS[code] ??
    'Last sync failed. Try running again or check your account settings.'
  )
}

function isTemplatePaused(template: SyncSchedulerTemplate): boolean {
  if (template.schedule_enabled !== undefined) {
    return !template.schedule_enabled
  }
  return template.paused
}

function isTemplateBusy(templateId: number): boolean {
  return templatePendingAction.value[templateId] !== undefined
}

function setTemplatePending(templateId: number, action?: 'run' | 'toggle' | 'delete') {
  const next = { ...templatePendingAction.value }
  if (action) {
    next[templateId] = action
  } else {
    delete next[templateId]
  }
  templatePendingAction.value = next
}

async function runTemplateNow(template: SyncSchedulerTemplate) {
  if (isTemplateBusy(template.template_id)) return
  setTemplatePending(template.template_id, 'run')
  schedulerError.value = null
  try {
    await migrationApi.runScheduledMigrationTemplateNow(template.template_id)
    await loadSchedulerState()
  } catch (err) {
    const message = `Could not run "${template.name}": ${formatActionError(err)}`
    await loadSchedulerState().catch(() => {})
    schedulerError.value = message
  } finally {
    setTemplatePending(template.template_id)
  }
}

async function toggleTemplateSchedule(template: SyncSchedulerTemplate) {
  if (isTemplateBusy(template.template_id)) return
  const nextEnabled = isTemplatePaused(template)
  setTemplatePending(template.template_id, 'toggle')
  schedulerError.value = null
  try {
    await migrationApi.setMigrationTemplateScheduleEnabled(template.template_id, nextEnabled)
    await loadSchedulerState()
  } catch (err) {
    schedulerError.value = `Could not ${nextEnabled ? 'resume' : 'pause'} "${template.name}": ${formatActionError(err)}`
  } finally {
    setTemplatePending(template.template_id)
  }
}

async function deleteScheduledTemplate(template: SyncSchedulerTemplate) {
  if (isTemplateBusy(template.template_id)) return
  const confirmed = await confirm(
    `Delete scheduled playlist sync "${template.name}"? This removes the saved preset and stops future automatic runs.`,
    {
      title: 'Delete Scheduled Sync',
      variant: 'danger',
      confirmLabel: 'Delete',
    },
  )
  if (!confirmed) return
  setTemplatePending(template.template_id, 'delete')
  schedulerError.value = null
  try {
    await migrationApi.deleteMigrationTemplate(template.template_id)
    await loadSchedulerState()
  } catch (err) {
    schedulerError.value = `Could not delete "${template.name}": ${formatActionError(err)}`
  } finally {
    setTemplatePending(template.template_id)
  }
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
    schedulerError.value = `Could not load scheduler state: ${formatActionError(err)}`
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
    schedulerError.value = `Could not update automatic sync: ${formatActionError(err)}`
  } finally {
    schedulerPending.value = false
  }
}

// Service list for sync settings UI
const syncServicesList = STREAMING_SERVICE_IDS.map((key) => ({
  key,
  label: formatServiceName(key),
}))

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

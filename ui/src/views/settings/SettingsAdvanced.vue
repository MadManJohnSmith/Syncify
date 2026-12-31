<template>
  <div class="space-y-8">
    <!-- Loading State -->
    <div v-if="advancedSettings.isLoading.value" class="flex items-center justify-center py-12">
      <div class="animate-spin rounded-full h-8 w-8 border-2 border-accent border-t-transparent"></div>
    </div>
    <template v-else>
      <!-- Logging Section -->
      <section id="advanced-logging" class="space-y-4">
        <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line flex items-center gap-2">
          <span class="material-symbols-outlined text-accent-ink">description</span> Logging
        </h3>
        <div class="flex items-center justify-between p-4 bg-shell border border-line rounded-lg">
          <label for="advanced-log-level" class="font-medium text-ink">Log Level</label>
          <select id="advanced-log-level" :value="advancedSettings.settings.log_level" @change="onLoggingChange('log_level', getEventValue($event))" class="px-3 py-2 bg-surface border border-line rounded-lg text-sm text-ink">
            <option v-for="opt in advancedSettings.logLevelOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
          </select>
        </div>
        <BaseToggle
          title="Log to File"
          subtitle="Write the application log next to your data directory"
          :checked="advancedSettings.settings.log_to_file"
          @click="onLoggingChange('log_to_file', !advancedSettings.settings.log_to_file)"
        />
        <!-- S-17: el nivel y el fichero de log se leen al arrancar. -->
        <p class="text-xs" :class="loggingChanged ? 'text-warn' : 'text-ink-2'" data-testid="advanced-logging-restart">
          {{ loggingChanged ? 'Restart Syncify to apply the new logging settings.' : 'Logging changes apply the next time Syncify starts.' }}
        </p>
      </section>

      <!-- #197 (SB02): las secciones Workers y Cache se ocultan — sus
           ajustes no tienen lector operativo; reapertura en
           docs/auditoria/matriz-ajustes.md. -->

      <!-- Network Section -->
      <section id="advanced-network" class="space-y-4">
        <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line flex items-center gap-2">
          <span class="material-symbols-outlined text-accent-ink">wifi</span> Network
        </h3>
        <!-- #197 (SB02): el timeout de red se oculta — sin lector operativo. -->
        <div class="grid grid-cols-2 gap-4">
          <div class="p-4 bg-shell border border-line rounded-lg">
            <label class="text-sm font-medium text-ink block mb-2" for="advanced-max-retries">Retries</label>
            <input type="number" min="0" max="10" id="advanced-max-retries" :value="advancedSettings.settings.max_retries" @change="updateClamped('max_retries', getEventValue($event), 0, 10)" class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-sm text-ink"/>
          </div>
          <div class="p-4 bg-shell border border-line rounded-lg">
            <label class="text-sm font-medium text-ink block mb-2" for="advanced-retry-delay">Retry delay (s)</label>
            <input type="number" min="1" max="60" id="advanced-retry-delay" :value="advancedSettings.settings.retry_delay_seconds" @change="updateClamped('retry_delay_seconds', getEventValue($event), 1, 60)" class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-sm text-ink"/>
          </div>
        </div>
      </section>

       <!-- Debug Section -->
       <section id="advanced-debug" class="space-y-4">
         <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line flex items-center gap-2">
           <span class="material-symbols-outlined text-accent-ink">bug_report</span> Debug
         </h3>
         <div v-if="isDevBuild" class="p-4 space-y-2">
           <button type="button" class="btn btn--primary" @click="runDeezerCookieProbe">Run Deezer cookie probe</button>
           <pre v-if="deezerProbeReport" class="whitespace-pre-wrap text-xs text-ink-2">{{ deezerProbeReport }}</pre>
         </div>
         
         <!-- #197 (SB02): los toggles de debug y de logs verbosos se ocultan
              — ningún código los lee (el runtime de logging solo consume el
              nivel y el vuelcado a fichero); reapertura en la matriz. -->

         <!-- S-17: los fallos de diagnóstico, vacuum y reset se ven aquí. -->
         <ErrorMessage
           v-if="advancedSettings.error.value"
           variant="inline"
           title="Advanced action failed"
           :message="advancedSettings.error.value"
           data-testid="advanced-error"
         />

         <!-- S-17: el informe de Batch Health Check se muestra. -->
         <div v-if="healthReport" class="p-3 bg-surface border border-line rounded-lg text-sm space-y-2" data-testid="advanced-batch-health">
           <p class="flex items-center gap-2 font-medium" :class="healthReport.healthy ? 'text-ok' : 'text-error'">
             <span class="material-symbols-outlined text-lg">{{ healthReport.healthy ? 'check_circle' : 'error' }}</span>
             {{ healthReport.healthy ? 'Everything looks healthy' : 'Problems found' }}
           </p>
           <dl class="grid grid-cols-2 gap-x-4 gap-y-1 text-xs text-ink-2">
             <dt>Database</dt><dd class="text-ink">{{ healthReport.database_integrity || (healthReport.database_healthy ? 'ok' : 'problem') }}</dd>
             <dt>Queue</dt><dd class="text-ink">{{ healthReport.queue_queued ?? 0 }} queued · {{ healthReport.queue_failed ?? 0 }} failed</dd>
             <dt>Downloads on disk</dt><dd class="text-ink">{{ healthReport.downloads_verified_on_disk ?? 0 }} found · {{ healthReport.downloads_missing_on_disk ?? 0 }} missing</dd>
             <dt>Staging leftovers</dt><dd class="text-ink">{{ healthReport.staging_orphans_count ?? 0 }}</dd>
           </dl>
           <ul v-if="healthReport.issues?.length" class="list-disc pl-5 text-xs text-ink select-text">
             <li v-for="issue in healthReport.issues" :key="issue">{{ issue }}</li>
           </ul>
         </div>

         <!-- Diagnostic Results -->
         <div v-if="advancedSettings.diagnostics.value.length > 0" class="space-y-2 mt-4">
           <div v-for="diag in advancedSettings.diagnostics.value" :key="diag.check_name" class="p-3 bg-surface border border-line rounded-lg flex items-center justify-between text-sm">
             <div class="flex items-center gap-3">
               <span class="material-symbols-outlined text-lg" :class="diag.status === 'ok' ? 'text-ok' : 'text-error'">
                 {{ diag.status === 'ok' ? 'check_circle' : 'error' }}
               </span>
               <span class="text-ink">{{ diag.check_name }}</span>
             </div>
             <span class="text-ink-2 text-xs">{{ diag.message }} ({{ diag.duration_ms }}ms)</span>
           </div>
         </div>

         <div class="flex flex-wrap gap-3 mt-4">
           <button type="button" data-testid="run-diagnostics" :disabled="advancedSettings.isRunningDiagnostics.value" @click="advancedSettings.runDiagnostics()" class="btn btn--primary">{{ advancedSettings.isRunningDiagnostics.value ? 'Running diagnostics…' : 'Run Diagnostics' }}</button>
           <button type="button" @click="runBatchHealthCheck" :disabled="advancedSettings.isRunningBatchHealthCheck.value" class="btn btn--secondary">Batch Health Check</button>
           <button type="button" data-testid="vacuum-database" :disabled="advancedSettings.isVacuuming.value" @click="confirmVacuum" class="btn btn--secondary">{{ advancedSettings.isVacuuming.value ? 'Vacuuming…' : 'Vacuum Database' }}</button>
           <button type="button" data-testid="reset-advanced-settings" @click="confirmResetAdvanced" class="btn btn--danger">Reset current tab</button>
         </div>
       </section>

       <!-- Library Repairs Section (relocated from SettingsMetadata.vue) -->
       <section id="advanced-repairs" class="space-y-4" data-testid="advanced-library-repairs">
         <button
           type="button"
           class="w-full pb-2 border-b border-line flex items-center justify-between gap-2 text-left group"
           :aria-expanded="showLibraryRepairs"
           aria-controls="advanced-library-repairs-body"
           data-testid="advanced-library-repairs-toggle"
           @click="showLibraryRepairs = !showLibraryRepairs"
         >
           <span class="text-lg font-semibold text-ink flex items-center gap-2">
             <span class="material-symbols-outlined text-accent-ink">build</span>
             Library Repairs
           </span>
           <span class="flex items-center gap-2 text-xs text-ink-2">
             <span>{{ showLibraryRepairs ? 'Hide tools' : 'Show tools' }}</span>
             <span
               class="material-symbols-outlined text-[20px] text-ink-2 transition-transform"
               :class="{ 'rotate-180': showLibraryRepairs }"
               aria-hidden="true"
             >expand_more</span>
           </span>
         </button>

         <div v-if="showLibraryRepairs" id="advanced-library-repairs-body" class="space-y-4" data-testid="advanced-library-repairs-body">
           <!-- S158: Tidal Metadata & Path Repair Dry-Run Section -->
           <div class="p-4 bg-shell border border-line rounded-lg flex flex-col sm:flex-row sm:items-center justify-between gap-4" data-testid="repair-tidal-section">
             <div>
               <h4 class="text-sm font-semibold text-ink flex items-center gap-2">
                 <span>Tidal Metadata &amp; Path Repair</span>
                 <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-info/10 text-info border border-info/20">Dry-Run</span>
               </h4>
               <p class="text-xs text-ink-2 mt-1">Inspect planned non-mutating fixes for incomplete Tidal downloads, tag corrections, and ghost track cleanups.</p>
             </div>
             <div class="flex items-center gap-2 shrink-0">
               <button
                 type="button"
                 data-testid="advanced-open-repair-history"
                 @click="showRepairHistoryModal = true"
                 class="btn btn--compact btn--secondary"
               >
                 <span class="material-symbols-outlined text-[16px]">history_edu</span>
                 Repair History
               </button>
               <button
                 type="button"
                 data-testid="advanced-open-tidal-repair"
                 @click="showTidalRepairModal = true"
                 class="btn btn--compact btn--primary"
               >
                 <span class="material-symbols-outlined text-[16px]">build_circle</span>
                 Review Repair Plan
               </button>
             </div>
           </div>

           <!-- S143B/S159: Retroactive Track Version Disambiguation Repair -->
           <div class="p-4 bg-shell border border-line rounded-lg flex flex-col sm:flex-row sm:items-center justify-between gap-4" data-testid="repair-disambiguation-section">
             <div>
               <h4 class="text-sm font-semibold text-ink flex items-center gap-2">
                 <span>Track Version Disambiguation Repair</span>
                 <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-info/10 text-info border border-info/20">Dry-Run Plan</span>
               </h4>
               <p class="text-xs text-ink-2 mt-1">Detect duplicate album titles saved under identical filenames, then rename audio + LRC sidecars with SHA-256 verification and automatic rollback.</p>
             </div>
             <button
               type="button"
               data-testid="advanced-open-disambiguation-repair"
               @click="showDisambiguationRepairModal = true"
               class="btn btn--compact btn--primary shrink-0"
             >
               <span class="material-symbols-outlined text-[16px]">drive_file_rename_outline</span>
               Review Renames
             </button>
           </div>

           <!-- #716: files renamed to `NN - Title [<uuid>].ext` by the #712 bug -->
           <div class="p-4 bg-shell border border-line rounded-lg flex flex-col sm:flex-row sm:items-center justify-between gap-4" data-testid="repair-uuid-revert-section">
             <div>
               <h4 class="text-sm font-semibold text-ink flex items-center gap-2">
                 <span>Files Renamed With a MusicBrainz ID</span>
               </h4>
               <p class="text-xs text-ink-2 mt-1">An old bug could rename files to <code>NN - Title [id].ext</code>. Review the proposed names and restore them; nothing changes until you confirm.</p>
             </div>
             <button
               type="button"
               data-testid="advanced-open-uuid-revert"
               @click="showUuidRenameRevertModal = true"
               class="btn btn--compact btn--primary shrink-0"
             >
               <span class="material-symbols-outlined text-[16px]">undo</span>
               Find Renamed Files
             </button>
           </div>
         </div>
       </section>

       <!-- Reports Section: the only entry point to `save_user_report` now that
            the help panel is gone. Reports land next to the logs configured
            above, as local files; nothing is uploaded. -->
       <section id="advanced-reports" class="space-y-4" data-testid="advanced-user-reports">
         <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line flex items-center gap-2">
           <span class="material-symbols-outlined text-accent-ink">bug_report</span> Reports &amp; Feedback
         </h3>
         <div class="grid grid-cols-1 md:grid-cols-2 gap-4">
           <div class="p-4 bg-shell border border-line rounded-lg flex flex-col items-start gap-3">
             <div class="flex items-center gap-2">
               <span class="material-symbols-outlined text-error">bug_report</span>
               <p class="text-sm font-medium text-ink">Report a bug</p>
             </div>
             <p class="text-xs text-ink-2">
               Describe what happened, optionally with the steps to reproduce and the system log. Saved locally.
             </p>
             <button
               type="button"
               data-testid="advanced-open-bug-report"
               class="btn btn--primary"
               @click="openReportsModal('bug')"
             >
               Report a bug
             </button>
           </div>
           <div class="p-4 bg-shell border border-line rounded-lg flex flex-col items-start gap-3">
             <div class="flex items-center gap-2">
               <span class="material-symbols-outlined text-info">chat</span>
               <p class="text-sm font-medium text-ink">Send feedback</p>
             </div>
             <p class="text-xs text-ink-2">
               Tell us what to improve, or request a feature. Saved locally, never uploaded.
             </p>
             <button
               type="button"
               data-testid="advanced-open-feedback"
               class="btn btn--secondary"
               @click="openReportsModal('feedback')"
             >
               Send feedback
             </button>
           </div>
         </div>
         <p class="text-xs text-ink-2" data-testid="advanced-reports-destination">
           Reports and feedback are written as files under your Syncify reports folder, next to the app
           logs. They are never sent to a server.
         </p>
       </section>

       <p class="text-xs text-ink-3">
         Your review choices are saved on this device to improve suggestions.
         <button type="button" class="underline" data-testid="advanced-delete-decisions" @click="deleteDecisions">Delete</button>
       </p>

       <!-- Danger Zone Section -->
       <section
         class="space-y-4 rounded-xl border border-error/30 bg-error/5 p-5"
         data-testid="advanced-danger-zone"
       >
         <h3 class="text-lg font-semibold text-error pb-2 border-b border-error/20 flex items-center gap-2">
           <span class="material-symbols-outlined text-error">warning</span> Danger Zone
         </h3>
         <div class="flex flex-col sm:flex-row sm:items-center justify-between gap-4">
           <div>
             <h4 class="text-sm font-medium text-ink">Reset Database</h4>
             <p class="text-xs text-ink-2 mt-0.5">Delete all library data (tracks, albums, artists, playlists). Your service accounts and every settings value are kept. This cannot be undone.</p>
           </div>
           <button
             type="button"
             @click="confirmResetDatabase"
             :disabled="resettingDatabase"
             :aria-busy="resettingDatabase"
             data-testid="reset-database"
             class="btn btn--danger-solid shrink-0 disabled:cursor-progress"
           >
             <span v-if="resettingDatabase" class="material-symbols-outlined text-[18px] animate-spin">progress_activity</span>
             {{ resettingDatabase ? 'Resetting…' : 'Reset Database' }}
           </button>
         </div>
       </section>
    </template>

    <!-- Report / feedback forms. Kept in their own component so both entry
         points share the same validation, loading state and saved-path
         confirmation. -->
    <UserReportsModal v-model="showReportsModal" :initial-mode="reportsInitialMode" @saved="onReportSaved" />

    <!-- S158: Tidal Repair Review Modal -->
    <TidalRepairReviewModal v-model="showTidalRepairModal" />

    <!-- S143B/S159: Track Version Disambiguation Repair Review Modal -->
    <DisambiguationRepairReviewModal v-model="showDisambiguationRepairModal" />

    <!-- #716: restore files renamed with a MusicBrainz ID -->
    <UuidRenameRevertModal v-model="showUuidRenameRevertModal" />

    <!-- S163: Applied Repairs History Modal -->
    <RepairHistoryModal v-model="showRepairHistoryModal" />
  </div>
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
import { ref, onMounted, computed } from 'vue'
import { debugDeezerCookieProbe } from '@/api/accounts'
import { deleteDecisionHistory } from '@/api/librarySignals'
import { resetLibraryDatabase } from '@/api/library'
// El compilador de plantillas no acepta `import.meta` en expresiones: se
// materializa aquí. Coincide con `#[cfg(debug_assertions)]` del comando solo
// en el par desarrollo (`tauri dev` = debug cargo + vite dev).
const isDevBuild = import.meta.env.DEV
const deezerProbeReport = ref('')
async function runDeezerCookieProbe() {
  deezerProbeReport.value = await debugDeezerCookieProbe()
}
// R13: unified confirm/alert (previously native plugin-dialog, outside the window).
import { confirm, confirmDestructive, alert } from '@/composables/useToast'
import { useAdvancedSettings } from '@/composables/useAdvancedSettings'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import { useToast } from '@/composables/useToast'
import UserReportsModal from '@/components/UserReportsModal.vue'
import TidalRepairReviewModal from '@/components/TidalRepairReviewModal.vue'
import DisambiguationRepairReviewModal from '@/components/DisambiguationRepairReviewModal.vue'
import UuidRenameRevertModal from '@/components/UuidRenameRevertModal.vue'
import RepairHistoryModal from '@/components/RepairHistoryModal.vue'

const showLibraryRepairs = ref(false)
const showTidalRepairModal = ref(false)
const showDisambiguationRepairModal = ref(false)
const showUuidRenameRevertModal = ref(false)
const showRepairHistoryModal = ref(false)

const getEventValue = (e: any) => e.target?.value || ''

const advancedSettings = useAdvancedSettings()
const toast = useToast()

// S-17: nivel y fichero de log se aplican al reiniciar; se avisa tras cambiarlos.
const loggingChanged = ref(false)
async function onLoggingChange(field: 'log_level' | 'log_to_file', value: string | boolean) {
  await advancedSettings.updateField(field, value as never)
  if (!advancedSettings.error.value) loggingChanged.value = true
}

interface HealthView {
  healthy?: boolean
  database_healthy?: boolean
  database_integrity?: string
  queue_queued?: number
  queue_failed?: number
  downloads_verified_on_disk?: number
  downloads_missing_on_disk?: number
  staging_orphans_count?: number
  issues?: string[]
}
const healthReport = computed(() => advancedSettings.batchHealthReport.value as HealthView | null)

// Reports & feedback modal (the entry point to `save_user_report`)
const showReportsModal = ref(false)
const reportsInitialMode = ref<'bug' | 'feedback'>('bug')

function openReportsModal(mode: 'bug' | 'feedback') {
  reportsInitialMode.value = mode
  showReportsModal.value = true
}

/** The modal already shows the backend path; the toast only confirms. */
function onReportSaved(filePath: string) {
  if (!filePath) {
    console.error('User report saved without a file path')
  }
}

// Clamp value to [min, max] range — prevents out-of-bounds persistence
function clampValue(val: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, val))
}

// Clamped update wrappers for numeric inputs
function updateClamped(field: string, raw: string, min: number, max: number) {
  const clamped = clampValue(Number(raw) || min, min, max)
  advancedSettings.updateField(field as any, clamped)
}

async function runBatchHealthCheck() {
  try {
    await advancedSettings.runBatchHealthCheck()
  } catch (e) {
    console.error('Batch health check failed:', e)
  }
}

async function confirmVacuum() {
  const confirmed = await confirm('This will compact the database file. The app may be unresponsive briefly. Continue?', {
    title: 'Vacuum Database',
    variant: 'warning'
  })
  if (confirmed !== true) return
  if (await advancedSettings.vacuumDatabase()) toast.success('Database compacted')
}

async function confirmResetAdvanced() {
  const confirmed = await confirmDestructive('Reset all Advanced tab settings to their default values? Other settings tabs will not be affected.', {
    title: 'Reset current tab',
    confirmLabel: 'Reset tab settings'
  })
  if (confirmed !== true) return
  await advancedSettings.resetToDefaults('advanced')
}

const resettingDatabase = ref(false)

// Reset database with confirmation (R13: unified guard in the app)
async function confirmResetDatabase() {
  const confirmed = await confirmDestructive('Are you sure you want to reset your library? This will delete all tracks, albums, artists, and playlists. Your accounts and settings will be preserved. This cannot be undone.', {
    title: 'Reset Database',
    confirmLabel: 'Reset database'
  })

  if (confirmed !== true) return

  // #490: con ~20k pistas el borrado tarda; el botón muestra que sigue trabajando.
  resettingDatabase.value = true
  try {
    const result = await resetLibraryDatabase()
    await alert(result, { title: 'Database Reset', variant: 'info' })
  } catch (err) {
    console.error('Failed to reset database:', err)
    await alert('Failed to reset database: ' + err, { title: 'Error', variant: 'danger' })
  } finally {
    resettingDatabase.value = false
  }
}

onMounted(async () => {
  // S-01: siempre leer lo guardado; antes nunca cargaba porque log_level
  // empieza en 'info'.
  await advancedSettings.loadSettings()
})

async function deleteDecisions() {
  const confirmed = await confirmDestructive('Delete the saved history of your review choices? Your library does not change.', {
    title: 'Delete history',
    confirmLabel: 'Delete history'
  })
  if (confirmed !== true) return
  try {
    await deleteDecisionHistory()
    toast.success('History deleted')
  } catch (cause) {
    toast.error(formatActionError(cause))
  }
}
</script>

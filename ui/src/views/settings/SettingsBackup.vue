<template>
  <div class="space-y-6">
    <!-- Export Card -->
    <div class="p-6 rounded-2xl bg-surface border border-line shadow-sm space-y-4">
      <div class="flex items-center gap-3">
        <div class="h-10 w-10 rounded-xl bg-accent-soft text-accent-ink flex items-center justify-center shrink-0">
          <span class="material-symbols-outlined text-[24px]">file_upload</span>
        </div>
        <div>
          <h3 class="text-lg font-bold text-ink">Export Library Backup</h3>
          <p class="text-sm text-ink-2">Export your complete library, favorites, playlists, settings, and account metadata to a portable JSON backup file.</p>
        </div>
      </div>

      <div class="pt-2 flex items-center gap-3">
        <button 
          type="button"
          @click="handleExport"
          :disabled="isExporting"
          class="min-h-8 px-5 py-2.5 bg-accent hover:bg-accent-hover text-on-accent rounded-lg text-sm font-medium shadow-md shadow-accent/20 transition-all disabled:opacity-50 flex items-center gap-2"
        >
          <span class="material-symbols-outlined text-[18px]" :class="{ 'animate-spin': isExporting }">upload</span>
          {{ isExporting ? 'Exporting...' : 'Export Backup File' }}
        </button>
      </div>

      <p class="text-xs text-ink-2" data-testid="backup-secrets-note">
        The backup never contains credentials or webview profiles. Restoring it on another machine keeps your accounts, but you must reconnect each service to start a new session.
      </p>

      <div v-if="lastExportResult" class="p-4 bg-ok/10 border border-ok/30 rounded-xl space-y-1">
        <p class="text-sm font-semibold text-ok flex items-center gap-2">
          <span class="material-symbols-outlined text-[18px]">check_circle</span>
          Backup Exported Successfully
        </p>
        <p v-if="lastExportResult.savedAt" class="text-xs text-ink-2" data-testid="backup-export-date">{{ formatSavedAt(lastExportResult.savedAt) }}</p>
        <p class="text-xs text-ink-2 font-mono truncate">Path: {{ lastExportResult.file_path }}</p>
        <p class="text-xs text-ink-2">
          {{ lastExportResult.tracks_count }} tracks, {{ lastExportResult.albums_count }} albums, {{ lastExportResult.artists_count }} artists, {{ lastExportResult.playlists_count }} playlists ({{ (lastExportResult.file_size_bytes / 1024).toFixed(1) }} KB)
        </p>
      </div>
    </div>

    <!-- Import Card -->
    <div class="p-6 rounded-2xl bg-surface border border-line shadow-sm space-y-4">
      <div class="flex items-center gap-3">
        <div class="h-10 w-10 rounded-xl bg-info/10 text-info flex items-center justify-center shrink-0">
          <span class="material-symbols-outlined text-[24px]">file_download</span>
        </div>
        <div>
          <h3 class="text-lg font-bold text-ink">Import Library Backup</h3>
          <p class="text-sm text-ink-2">Restore your library, settings, and accounts from a previous Syncify backup file (.json) with integrity verification and atomic rollback. Credentials and profiles are never restored: reconnect each account afterwards.</p>
        </div>
      </div>

      <div class="flex items-center gap-3">
        <input
          type="text"
          v-model="importFilePath"
          aria-label="Backup file path"
          placeholder="Enter or paste absolute backup file path..."
          class="flex-1 px-4 py-2.5 bg-shell border border-line rounded-lg text-sm text-ink placeholder:text-ink-3 focus-visible:focus-ring"
        />
        <button
          type="button"
          class="btn btn--secondary shrink-0"
          data-testid="backup-browse"
          :disabled="isImporting"
          @click="browseBackup"
        >Browse…</button>
        <button
          v-if="!showImportConfirm"
          type="button"
          @click="showImportConfirm = true"
          :disabled="isImporting || !importFilePath.trim()"
          class="min-h-8 px-5 py-2.5 bg-info hover:bg-info/90 text-on-accent rounded-lg text-sm font-medium transition-all disabled:opacity-50 flex items-center gap-2"
        >
          <span class="material-symbols-outlined text-[18px]" :class="{ 'animate-spin': isImporting }">download</span>
          {{ isImporting ? 'Importing...' : 'Restore Backup' }}
        </button>
      </div>

      <p class="text-xs text-ink-2">The file must be in your Downloads or Documents folder, or in Syncify's data folder.</p>

      <!-- Confirmation prompt before restoring backup (BR-02) -->
      <div v-if="showImportConfirm" class="p-4 bg-info/10 border border-info/30 rounded-xl space-y-3">
        <div class="flex items-center gap-2 text-info font-semibold text-sm">
          <span class="material-symbols-outlined text-[20px]">help</span>
          <span>Restore the library from this backup?</span>
        </div>
        <p class="text-xs text-ink">
          Tracks, albums, favorites, and playlists will be imported from <code class="font-mono text-ink">{{ importFilePath }}</code>. Existing data will not be duplicated, and the operation is atomic. <strong data-testid="backup-settings-warning">Your current settings will be replaced.</strong>
        </p>
        <div class="flex items-center gap-3">
          <button
            type="button"
            @click="handleImport"
            :disabled="isImporting"
            class="min-h-8 px-4 py-2 bg-info hover:bg-info/90 text-on-accent rounded-lg text-xs font-semibold flex items-center gap-2 transition-colors"
          >
            <span class="material-symbols-outlined text-[16px]" :class="{ 'animate-spin': isImporting }">check</span>
            {{ isImporting ? 'Restoring...' : 'Yes, Restore Now' }}
          </button>
          <button
            type="button"
            @click="showImportConfirm = false"
            :disabled="isImporting"
            class="min-h-8 px-4 py-2 bg-elevated hover:bg-highest text-ink border border-line-control rounded-lg text-xs font-semibold transition-colors"
          >
            Cancel
          </button>
        </div>
      </div>

      <div v-if="lastImportResult" class="p-4 bg-ok/10 border border-ok/30 rounded-xl space-y-1">
        <p class="text-sm font-semibold text-ok flex items-center gap-2">
          <span class="material-symbols-outlined text-[18px]">check_circle</span>
          {{ lastImportResult.message }}
        </p>
        <p v-if="lastImportResult.savedAt" class="text-xs text-ink-2" data-testid="backup-import-date">{{ formatSavedAt(lastImportResult.savedAt) }}</p>
        <p v-if="lastImportResult.settings_rows_restored > 0 || lastImportResult.accounts_restored > 0" class="text-xs text-ink-2">
          Restored {{ lastImportResult.accounts_restored }} account(s) and {{ lastImportResult.settings_rows_restored }} settings row(s).
        </p>

        <!-- ADR-0007 decisión 11: las cuentas viajan sin credenciales ni
             perfiles; tras restaurar hay que reautenticar. -->
        <div
          v-if="accountsAwaitingReauth.length > 0"
          class="mt-2 p-3 rounded-lg bg-warn/10 border border-warn/30 space-y-2"
          data-testid="backup-awaiting-reauth"
        >
          <p class="text-xs font-semibold text-ink flex items-center gap-2">
            <span class="material-symbols-outlined text-[16px] text-warn">key_off</span>
            {{ accountsAwaitingReauth.length }} account(s) are without session
          </p>
          <p class="text-xs text-ink">
            No credentials or profiles were restored for
            <span class="font-medium">{{ accountsAwaitingReauth.join(', ') }}</span>.
            Your library is intact; reconnect each account to start a new session.
          </p>
          <RouterLink
            to="/accounts"
            data-testid="backup-reauth-link"
            class="inline-flex min-h-8 items-center gap-1 text-xs font-semibold text-accent-ink hover:underline"
          >
            Re-authenticate accounts
            <span class="material-symbols-outlined text-[14px]">arrow_forward</span>
          </RouterLink>
        </div>
      </div>
    </div>

    <!-- Physical Library Integrity & Reconciliation Safety Gate (BR-03: friendly explanation) -->
    <div class="p-6 rounded-2xl bg-surface border border-line shadow-sm space-y-6">
      <div class="flex items-center justify-between gap-4">
        <div class="flex items-center gap-3">
          <div class="h-10 w-10 rounded-xl bg-warn/10 text-warn flex items-center justify-center shrink-0">
            <span class="material-symbols-outlined text-[24px]">verified_user</span>
          </div>
          <div>
            <h3 class="text-lg font-bold text-ink">On-Disk File Integrity and Synchronization (Physical Library)</h3>
            <p class="text-sm text-ink-2">Check that audio files on disk match your Syncify library. Recover orphaned tracks, detect moved files, and clean up temporary files.</p>
          </div>
        </div>
        <span class="shrink-0 px-3 py-1 text-xs font-semibold rounded-full bg-warn/10 text-ink border border-warn/30">
          Safety Check
        </span>
      </div>

      <!-- Contextual help for the user (BR-03) -->
      <div class="p-4 rounded-xl bg-warn/10 border border-warn/20 text-xs text-ink space-y-2">
        <div class="flex items-center gap-2 font-bold text-ink">
          <span class="material-symbols-outlined text-[16px] text-warn">help</span>
          <span>How does physical file synchronization work?</span>
        </div>
        <p class="leading-relaxed text-ink-2">
          This feature compares your downloads folder with Syncify records to keep both safely synchronized:
        </p>
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-2 pt-1 text-[11px]">
          <div class="p-2 rounded-lg bg-surface border border-line text-ink-2">
            <strong class="text-ink block mb-0.5">Audit mode (dry run):</strong>
            Scans your disk and previews necessary changes <em>without modifying or deleting anything</em>.
          </div>
          <div class="p-2 rounded-lg bg-surface border border-line text-ink-2">
            <strong class="text-ink block mb-0.5">Apply mode (Execute):</strong>
            Applies corrections: relinks orphaned tracks found by ISRC or removes broken records if you authorize it.
          </div>
        </div>
      </div>

      <!-- Controls Grid -->
      <div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-4 gap-4 p-4 bg-shell border border-line rounded-xl">
        <!-- Execution Mode -->
        <div class="space-y-2">
          <span :id="`${formId}-mode-label`" class="block text-xs font-semibold uppercase tracking-wider text-ink-2">Mode</span>
          <div role="group" :aria-labelledby="`${formId}-mode-label`" class="flex rounded-lg bg-elevated p-1">
            <button
              type="button"
              @click="reconcileOptions.dryRun = true"
              :class="['flex-1 min-h-8 py-1 text-xs font-medium rounded-md transition-all', reconcileOptions.dryRun ? 'bg-surface text-accent-ink shadow-xs' : 'text-ink-2 hover:text-ink']"
            >
              Dry run (Audit)
            </button>
            <button
              type="button"
              @click="reconcileOptions.dryRun = false"
              :class="['flex-1 min-h-8 py-1 text-xs font-medium rounded-md transition-all', !reconcileOptions.dryRun ? 'bg-warn text-on-accent shadow-xs' : 'text-ink-2 hover:text-ink']"
            >
              Apply (Execute)
            </button>
          </div>
        </div>

        <!-- Missing File Policy -->
        <div class="space-y-2">
          <label :for="`${formId}-missing-policy`" class="text-xs font-semibold uppercase tracking-wider text-ink-2">Missing File Policy</label>
          <select
            :id="`${formId}-missing-policy`"
            v-model="reconcileOptions.missingFilePolicy"
            class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-xs font-medium text-ink focus-visible:focus-ring"
          >
            <option value="report_only">Report Only (Safe)</option>
            <option value="mark_missing">Mark Missing</option>
            <option value="delete_record">Delete Record (Destructive)</option>
          </select>
        </div>

        <!-- Orphan Policy -->
        <div class="space-y-2">
          <label :for="`${formId}-orphan-policy`" class="text-xs font-semibold uppercase tracking-wider text-ink-2">Orphan Policy</label>
          <select
            :id="`${formId}-orphan-policy`"
            v-model="reconcileOptions.orphanPolicy"
            class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-xs font-medium text-ink focus-visible:focus-ring"
          >
            <option value="report_only">Report Only</option>
            <option value="relink_if_exact_identity">Relink Exact Identity (ISRC / ID)</option>
            <option value="ignore">Ignore Orphans</option>
          </select>
        </div>

        <!-- Staging Policy -->
        <div class="space-y-2">
          <label :for="`${formId}-staging-policy`" class="text-xs font-semibold uppercase tracking-wider text-ink-2">Staging Policy</label>
          <select
            :id="`${formId}-staging-policy`"
            v-model="reconcileOptions.stagingPolicy"
            class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-xs font-medium text-ink focus-visible:focus-ring"
          >
            <option value="report_only">Report Only</option>
            <option value="purge_safe_residuals">Purge Safe Residuals</option>
          </select>
        </div>
      </div>

      <!-- Destructive Action Warning & Confirmation Gate -->
      <div v-if="!reconcileOptions.dryRun && reconcileOptions.missingFilePolicy === 'delete_record'" class="p-4 bg-error/10 border border-error/30 rounded-xl space-y-3">
        <div class="flex items-center gap-2 text-error font-semibold text-sm">
          <span class="material-symbols-outlined text-[20px]">warning</span>
          <span>Explicit Authorization Required to Delete Records</span>
        </div>
        <p class="text-xs text-ink">
          Permanently deleting download database records cannot be undone without restoring from a backup. An automatic transactional backup will be recorded prior to mutation.
        </p>
        <label class="flex items-center gap-2 text-xs font-medium text-ink cursor-pointer select-none">
          <input
            type="checkbox"
            v-model="reconcileOptions.confirmDelete"
            class="rounded border-line text-error accent-error focus:ring-error"
          />
          <span>I explicitly authorize deleting orphaned/missing download records</span>
        </label>
      </div>

      <!-- Trigger Action Button -->
      <div class="flex items-center justify-between pt-2">
        <button
          type="button"
          @click="handleReconciliation"
          :disabled="isReconciling || (!reconcileOptions.dryRun && reconcileOptions.missingFilePolicy === 'delete_record' && !reconcileOptions.confirmDelete)"
          :class="[
            'min-h-8 px-5 py-2.5 rounded-lg text-sm font-medium transition-all disabled:opacity-50 flex items-center gap-2 shadow-sm',
            reconcileOptions.dryRun 
              ? 'bg-accent hover:bg-accent-hover text-on-accent shadow-accent/20'
              : 'bg-warn hover:bg-warn/90 text-on-accent shadow-warn/20'
          ]"
        >
          <span class="material-symbols-outlined text-[18px]" :class="{ 'animate-spin': isReconciling }">
            {{ isReconciling ? 'sync' : (reconcileOptions.dryRun ? 'find_in_page' : 'security') }}
          </span>
          {{ isReconciling ? 'Processing...' : (reconcileOptions.dryRun ? 'Audit Library Integrity' : 'Apply Reversible Reconciliation') }}
        </button>

        <div v-if="lastReconcileReport" class="flex items-center gap-2">
          <button
            type="button"
            @click="copyReportJson"
            class="min-h-8 px-3 py-2 bg-elevated hover:bg-highest text-ink border border-line-control rounded-lg text-xs font-medium transition-colors flex items-center gap-2"
            title="Copy full JSON report to clipboard"
          >
            <span class="material-symbols-outlined text-[16px]">content_copy</span>
            Copy JSON
          </button>
          <button
            type="button"
            @click="exportReportJson"
            class="min-h-8 px-3 py-2 bg-elevated hover:bg-highest text-ink border border-line-control rounded-lg text-xs font-medium transition-colors flex items-center gap-2"
            title="Download JSON report"
          >
            <span class="material-symbols-outlined text-[16px]">download</span>
            Download Report
          </button>
        </div>
      </div>

      <!-- Report View -->
      <div v-if="lastReconcileReport" class="p-5 bg-shell border border-line rounded-xl space-y-4">
        <div class="flex items-center justify-between border-b border-line pb-3">
          <div class="flex items-center gap-2">
            <span :class="['px-2.5 py-0.5 rounded-full text-xs font-bold uppercase tracking-wider', lastReconcileReport.dryRun ? 'bg-info/10 text-info border border-info/20' : 'bg-ok/10 text-ok border border-ok/20']">
              {{ lastReconcileReport.dryRun ? 'Dry Run Report' : 'Applied Report' }}
            </span>
            <span class="text-xs text-ink-2 font-mono">{{ lastReconcileReport.timestamp }}</span>
          </div>
          <span v-if="lastReconcileReport.backupId" class="text-xs text-ink-2 font-mono">
            Backup ID: <strong class="text-ink">{{ lastReconcileReport.backupId }}</strong>
          </span>
        </div>

        <!-- Metrics Strip -->
        <div class="grid grid-cols-2 sm:grid-cols-4 gap-3">
          <div class="p-3 bg-surface border border-line rounded-lg text-center">
            <span class="text-[10px] uppercase font-bold text-ink-2 block">Verified Total</span>
            <span class="text-lg font-bold text-ok">{{ lastReconcileReport.verifiedTotal }}</span>
          </div>
          <div class="p-3 bg-surface border border-line rounded-lg text-center">
            <span class="text-[10px] uppercase font-bold text-ink-2 block">Missing Files</span>
            <span class="text-lg font-bold" :class="lastReconcileReport.missingFiles.length > 0 ? 'text-warn' : 'text-ink-2'">{{ lastReconcileReport.missingFiles.length }}</span>
          </div>
          <div class="p-3 bg-surface border border-line rounded-lg text-center">
            <span class="text-[10px] uppercase font-bold text-ink-2 block">Exact Relinked</span>
            <span class="text-lg font-bold" :class="lastReconcileReport.relinkedOrphans > 0 ? 'text-accent-ink' : 'text-ink-2'">{{ lastReconcileReport.relinkedOrphans }}</span>
          </div>
          <div class="p-3 bg-surface border border-line rounded-lg text-center">
            <span class="text-[10px] uppercase font-bold text-ink-2 block">Ambiguous Orphans</span>
            <span class="text-lg font-bold" :class="lastReconcileReport.ambiguousOrphans.length > 0 ? 'text-accent-ink' : 'text-ink-2'">{{ lastReconcileReport.ambiguousOrphans.length }}</span>
          </div>
        </div>

        <!-- Action Items Preview / Details -->
        <div v-if="lastReconcileReport.plannedActions && lastReconcileReport.plannedActions.length > 0" class="space-y-2">
          <h4 class="text-xs font-bold uppercase tracking-wider text-ink-2">
            {{ lastReconcileReport.dryRun ? 'Proposed Actions Preview' : 'Executed Actions' }} ({{ (lastReconcileReport.dryRun ? lastReconcileReport.plannedActions : lastReconcileReport.executedActions).length }})
          </h4>
          <div class="max-h-48 overflow-y-auto space-y-2 pr-1">
            <div
              v-for="(action, idx) in (lastReconcileReport.dryRun ? lastReconcileReport.plannedActions : lastReconcileReport.executedActions)"
              :key="idx"
              class="p-2.5 bg-surface border border-line rounded-lg flex items-center justify-between text-xs gap-2"
            >
              <div class="flex items-center gap-2 min-w-0">
                <span :class="['px-2 py-0.5 rounded text-[10px] font-mono font-bold uppercase shrink-0', 
                  action.actionType.includes('delete') ? 'bg-error/10 text-error' :
                  action.actionType.includes('relink') ? 'bg-ok/10 text-ok' :
                  action.actionType.includes('ambiguous') ? 'bg-accent-soft text-accent-ink' :
                  'bg-elevated text-ink-2'
                ]">
                  {{ action.actionType.replace(/_/g, ' ') }}
                </span>
                <span class="font-mono text-ink-2 truncate text-[11px]" :title="action.target">{{ action.target }}</span>
              </div>
              <span class="text-[11px] text-ink-2 shrink-0">{{ action.details }}</span>
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, computed } from 'vue'
import {
  exportLibrary,
  importLibrary,
  reconcileLibraryPhysicalState,
  type ExportLibraryResult,
  type ImportLibraryResult,
  type LibraryReconciliationReport,
  type ReconciliationOptions,
} from '@/api/library'
import { open } from '@tauri-apps/plugin-dialog'
import { confirm, confirmDestructive, useToast } from '@/composables/useToast'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import { reloadSettingsAfterRestore } from '@/composables/reloadSettings'
import { copyText } from '@/utils/clipboard'
import { nextFormId } from '@/utils/formId'

const formId = nextFormId('settings-backup')

const toast = useToast()
const { announcePolite } = useLiveAnnouncer()
const isExporting = ref(false)
const isImporting = ref(false)
const isReconciling = ref(false)
const importFilePath = ref('')
const showImportConfirm = ref(false)

const STORAGE_EXPORT_KEY = 'syncify_last_backup_export'
const STORAGE_IMPORT_KEY = 'syncify_last_backup_import'
const STORAGE_RECONCILE_KEY = 'syncify_last_backup_reconcile'

function loadStoredJson<T>(key: string): T | null {
  try {
    const raw = localStorage.getItem(key)
    return raw ? JSON.parse(raw) as T : null
  } catch {
    return null
  }
}

function saveStoredJson(key: string, val: any) {
  try {
    if (val) localStorage.setItem(key, JSON.stringify(val))
    else localStorage.removeItem(key)
  } catch {
    // ignore storage write errors
  }
}

type Stored<T> = T & { savedAt?: string }
const lastExportResult = ref<Stored<ExportLibraryResult> | null>(loadStoredJson(STORAGE_EXPORT_KEY))
const lastImportResult = ref<Stored<ImportLibraryResult> | null>(loadStoredJson(STORAGE_IMPORT_KEY))
const lastReconcileReport = ref<LibraryReconciliationReport | null>(loadStoredJson<LibraryReconciliationReport>(STORAGE_RECONCILE_KEY))

// Un resultado persistido por una versión anterior no trae el campo nuevo:
// normalizar aquí evita romper el render con un `undefined.length`.
const accountsAwaitingReauth = computed(() => lastImportResult.value?.accounts_awaiting_reauth ?? [])

const reconcileOptions = reactive<ReconciliationOptions>({
  dryRun: true,
  scope: { type: 'all' },
  missingFilePolicy: 'report_only',
  orphanPolicy: 'report_only',
  stagingPolicy: 'report_only',
  confirmDelete: false,
})

async function handleExport() {
  isExporting.value = true
  try {
    const res = await exportLibrary()
    lastExportResult.value = { ...res, savedAt: new Date().toISOString() }
    saveStoredJson(STORAGE_EXPORT_KEY, lastExportResult.value)
    announcePolite(`Backup exported successfully: ${res.tracks_count} tracks, ${res.albums_count} albums, ${res.artists_count} artists, ${res.playlists_count} playlists.`)
    if (res.tracks_count === 0) toast.warning('Backup file has no tracks', 'Your library is empty, so the backup holds settings only.')
    else toast.success(`Exported ${res.tracks_count} tracks to backup file`)
  } catch (e: any) {
    toast.error(`Export failed: ${e}`)
  } finally {
    isExporting.value = false
  }
}

const formatSavedAt = (iso: string) => new Date(iso).toLocaleString()

async function browseBackup() {
  try {
    const selected = await open({ multiple: false, filters: [{ name: 'Syncify backup', extensions: ['json'] }] })
    if (typeof selected === 'string') importFilePath.value = selected
  } catch (e) {
    toast.error(`Could not open the file picker: ${e}`)
  }
}

async function restoreFrom(path: string, ignoreChecksumError?: boolean) {
  const res = await importLibrary(path, ignoreChecksumError)
  lastImportResult.value = { ...res, savedAt: new Date().toISOString() }
  saveStoredJson(STORAGE_IMPORT_KEY, lastImportResult.value)
  const reauthCount = res.accounts_awaiting_reauth?.length ?? 0
  const reauthNote = reauthCount > 0
    ? ` ${reauthCount} account(s) require re-authentication.`
    : ''
  announcePolite(`${res.message}${reauthNote}`)
  toast.success(res.message)
  try {
    await reloadSettingsAfterRestore()
  } catch (e) {
    toast.error(`Restored, but the settings on screen could not be reloaded: ${e}. Restart Syncify.`)
  }
}

async function handleImport() {
  const path = importFilePath.value.trim()
  if (!path) return
  showImportConfirm.value = false
  isImporting.value = true
  try {
    try {
      await restoreFrom(path)
    } catch (e) {
      if (!String(e).includes('checksum mismatch')) throw e
      const anyway = await confirm(`${e}\n\nImport it anyway?`, {
        title: 'Backup checksum mismatch',
        variant: 'danger',
        confirmLabel: 'Import anyway',
      })
      if (anyway !== true) throw e
      await restoreFrom(path, true)
    }
  } catch (e: any) {
    toast.error(`Import failed: ${e}`)
  } finally {
    isImporting.value = false
  }
}

async function handleReconciliation() {
  const changes = reconcileOptions.missingFilePolicy !== 'report_only'
    || reconcileOptions.orphanPolicy === 'relink_if_exact_identity'
    || reconcileOptions.stagingPolicy !== 'report_only'
  if (!reconcileOptions.dryRun && changes) {
    const ok = reconcileOptions.missingFilePolicy === 'delete_record'
      ? await confirmDestructive('Permanently delete missing download records from the library database? This cannot be undone without restoring from a backup.', {
          title: 'Apply reconciliation',
          confirmLabel: 'Delete records',
        })
      : await confirm('Apply these changes to the library and its files?', {
          title: 'Apply reconciliation',
          variant: 'warning',
          confirmLabel: 'Apply',
        })
    if (ok !== true) return
  }
  isReconciling.value = true
  try {
    const report = await reconcileLibraryPhysicalState({
      dryRun: reconcileOptions.dryRun,
      scope: reconcileOptions.scope,
      missingFilePolicy: reconcileOptions.missingFilePolicy,
      orphanPolicy: reconcileOptions.orphanPolicy,
      stagingPolicy: reconcileOptions.stagingPolicy,
      confirmDelete: reconcileOptions.confirmDelete,
    })
    lastReconcileReport.value = report
    saveStoredJson(STORAGE_RECONCILE_KEY, report)
    if (report.dryRun) {
      toast.success(`Integrity audit complete: ${report.missingFiles.length} missing, ${report.orphanFiles.length} orphans`)
    } else {
      toast.success(`Reconciliation applied: ${report.purgedMissing} purged, ${report.relinkedOrphans} relinked`)
    }
  } catch (e: any) {
    toast.error(`Reconciliation failed: ${e}`)
  } finally {
    isReconciling.value = false
  }
}

async function copyReportJson() {
  if (!lastReconcileReport.value) return
  try {
    await copyText(JSON.stringify(lastReconcileReport.value, null, 2))
    toast.success('Report copied to clipboard')
  } catch {
    toast.error('Could not copy the report: use Download to save it instead')
  }
}

function exportReportJson() {
  if (!lastReconcileReport.value) return
  const blob = new Blob([JSON.stringify(lastReconcileReport.value, null, 2)], { type: 'application/json' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = `reconciliation_report_${lastReconcileReport.value.reportId}.json`
  a.click()
  URL.revokeObjectURL(url)
  toast.success('Report downloaded')
}
</script>

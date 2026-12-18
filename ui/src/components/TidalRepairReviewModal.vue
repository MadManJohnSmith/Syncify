<template>
  <BaseModal
    :open="modelValue"
    title="Tidal Metadata & Path Repair Review"
    subtitle="Inspect planned non-mutating fixes for incomplete Tidal downloads and ghost associations. Dry-run only."
    :icon="ICONS.action.tools"
    size="xl"
    @close="closeModal"
  >
    <div class="space-y-4">
      <div class="notice-banner is-warn">
        <AppIcon :name="ICONS.status.verified" size="md" class="shrink-0" />
        <span><strong>No files or database records will be changed.</strong> This review operates strictly in read-only dry-run mode.</span>
      </div>
      <div class="space-y-6">

        <!-- Loading State -->
        <div v-if="isLoading" class="py-16 flex flex-col items-center justify-center text-center space-y-3">
          <span class="material-symbols-outlined text-4xl text-accent animate-spin">progress_activity</span>
          <p class="text-sm font-medium text-ink">Computing dry-run repair audit...</p>
          <p class="text-xs text-text-secondary">Scanning downloads and correlating canonical Tidal tracks</p>
        </div>

        <!-- Error State -->
        <ErrorMessage
          v-else-if="errorMessage"
          variant="block"
          title="Failed to compute repair dry-run"
          :message="errorMessage"
          retry-label="Retry Dry-Run"
          @retry="fetchDryRun"
        />

        <!-- Empty State (No Repairs Required) -->
        <EmptyState
          v-else-if="repairItems.length === 0"
          :icon="ICONS.status.success"
          title="No Repairs Needed"
          hint="All Tidal downloads have complete metadata, valid tags, sidecars, and canonical storage paths."
        />

        <!-- Repair Items List -->
        <div v-else class="space-y-4">

          <!-- Summary Header -->
          <div class="flex items-center justify-between p-4 bg-elevated rounded-xl border border-line">
            <div class="flex items-center gap-3">
              <span class="px-2.5 py-1 text-xs font-bold rounded-lg bg-accent-soft text-accent">
                {{ repairItems.length }} {{ repairItems.length === 1 ? 'Repair Item' : 'Repair Items' }} Found
              </span>
              <span class="text-xs text-text-secondary">
                Corrupt or partial downloads detected for non-mutating preview
              </span>
            </div>
            <div class="flex items-center gap-2">
              <span class="text-xs font-medium text-green-600 dark:text-green-400 flex items-center gap-1">
                <span class="material-symbols-outlined text-[16px]">verified</span>
                100% Zero Audio Re-download
              </span>
            </div>
          </div>

          <!-- Cards Grid / Stack -->
          <div
            v-for="item in repairItems"
            :key="item.download_id"
            class="repair-item-card p-5 rounded-xl bg-surface border border-line shadow-xs space-y-4 transition-all hover:border-primary/40"
          >
            <!-- Card Header: IDs and Status -->
            <div class="flex items-start justify-between gap-4">
              <div class="space-y-1">
                <div class="flex items-center gap-2 flex-wrap">
                  <span class="px-2 py-0.5 text-xs font-bold rounded bg-elevated text-ink font-mono">
                    Download ID: #{{ item.download_id }}
                  </span>
                  <span class="px-2 py-0.5 text-xs font-medium rounded bg-blue-500/10 text-blue-600 dark:text-blue-400 font-mono">
                    Track ID: #{{ item.old_track_id }} &rarr; #{{ item.new_track_id }}
                  </span>
                  <span class="px-2 py-0.5 text-xs font-semibold rounded bg-green-500/10 text-green-600 dark:text-green-400 flex items-center gap-1">
                    <span class="material-symbols-outlined text-[14px]">bolt</span>
                    Confidence: {{ (item.confidence * 100).toFixed(0) }}%
                  </span>
                </div>
                <div class="text-xs text-text-secondary flex items-center gap-2">
                  <span>Provenance: <strong class="text-ink font-mono">{{ item.provenance }}</strong></span>
                </div>
              </div>

              <!-- No-Redownload Guarantee Badge -->
              <div class="shrink-0 text-right">
                <span
                  v-if="item.no_redownload_confirmed"
                  class="inline-flex items-center gap-1 px-2.5 py-1 rounded-full text-[11px] font-semibold bg-emerald-500/10 text-emerald-600 dark:text-emerald-400 border border-emerald-500/20"
                >
                  <span class="material-symbols-outlined text-[14px]">lock</span>
                  No-Redownload Guarantee
                </span>
              </div>
            </div>

            <!-- Metadata Diff Matrix -->
            <div class="grid grid-cols-1 md:grid-cols-2 gap-3 p-3.5 bg-gray-50 dark:bg-surface-highlight/40 rounded-xl text-xs">
              <div class="space-y-1">
                <span class="text-[10px] font-bold uppercase tracking-wider text-red-500 dark:text-red-400">Current (Partial / Corrupt)</span>
                <div class="font-medium text-ink space-y-0.5">
                  <p><span class="text-text-secondary">Title:</span> <span class="line-through text-ink-2">{{ item.old_title }}</span></p>
                  <p><span class="text-text-secondary">Artist:</span> <span class="line-through text-ink-2">{{ item.old_artist }}</span></p>
                  <p><span class="text-text-secondary">Album:</span> <span class="line-through text-ink-2">{{ item.old_album }}</span></p>
                </div>
              </div>

              <div class="space-y-1 border-t md:border-t-0 md:border-l border-line pt-2 md:pt-0 md:pl-3">
                <span class="text-[10px] font-bold uppercase tracking-wider text-emerald-500 dark:text-emerald-400">Target (Canonical Enriched)</span>
                <div class="font-semibold text-ink space-y-0.5">
                  <p><span class="text-text-secondary font-normal">Title:</span> <span class="text-emerald-600 dark:text-emerald-400">{{ item.new_title }}</span></p>
                  <p><span class="text-text-secondary font-normal">Artist:</span> <span class="text-emerald-600 dark:text-emerald-400">{{ item.new_artist }}</span></p>
                  <p><span class="text-text-secondary font-normal">Album:</span> <span class="text-emerald-600 dark:text-emerald-400">{{ item.new_album }}</span></p>
                </div>
              </div>
            </div>

            <!-- Path Transition -->
            <div class="space-y-1.5 text-xs font-mono">
              <div class="p-2 rounded-lg bg-red-500/5 dark:bg-red-500/10 border border-red-500/20 text-ink-2 break-all flex items-start gap-2">
                <span class="text-[10px] font-sans font-bold uppercase tracking-wider text-red-500 shrink-0 mt-1">Old Path:</span>
                <span>{{ item.old_path }}</span>
              </div>
              <div class="p-2 rounded-lg bg-emerald-500/5 dark:bg-emerald-500/10 border border-emerald-500/20 text-ink font-semibold break-all flex items-start gap-2">
                <span class="text-[10px] font-sans font-bold uppercase tracking-wider text-emerald-500 shrink-0 mt-1">New Path:</span>
                <span>{{ item.new_path }}</span>
              </div>
            </div>

            <!-- Operations & Verification Details -->
            <div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-4 gap-2 text-[11px]">
              <!-- Runtime Input SHA-256 -->
              <div class="p-2.5 rounded-lg bg-elevated border border-gray-200/60 dark:border-border-dark/60 space-y-1">
                <span class="font-bold text-text-secondary uppercase tracking-wider text-[10px]">Runtime Input SHA-256:</span>
                <p class="font-mono text-ink truncate" :title="item.old_hash || 'None'">
                  {{ item.old_hash ? item.old_hash.slice(0, 16) + '...' : 'Not Computed' }}
                </p>
              </div>

              <!-- FLAC Operation -->
              <div class="p-2.5 rounded-lg bg-elevated border border-gray-200/60 dark:border-border-dark/60 space-y-1">
                <span class="font-bold text-text-secondary uppercase tracking-wider text-[10px]">Expected Operation:</span>
                <p class="text-ink truncate" :title="item.flac_operation">
                  {{ item.flac_operation }}
                </p>
              </div>

              <!-- LRC Operation -->
              <div class="p-2.5 rounded-lg bg-elevated border border-gray-200/60 dark:border-border-dark/60 space-y-1">
                <span class="font-bold text-text-secondary uppercase tracking-wider text-[10px]">LRC Operation:</span>
                <p class="text-ink truncate" :title="item.lrc_operation">
                  {{ item.lrc_operation }}
                </p>
              </div>

              <!-- Cover Operation -->
              <div class="p-2.5 rounded-lg bg-elevated border border-gray-200/60 dark:border-border-dark/60 space-y-1">
                <span class="font-bold text-text-secondary uppercase tracking-wider text-[10px]">Cover Operation:</span>
                <p class="text-ink truncate" :title="item.cover_operation">
                  {{ item.cover_operation }}
                </p>
              </div>
            </div>

            <!-- Ghost Cleanup Action -->
            <div class="p-2.5 rounded-lg bg-purple-500/5 dark:bg-purple-500/10 border border-purple-500/20 text-xs flex items-center justify-between gap-3">
              <div class="flex items-center gap-2">
                <span class="material-symbols-outlined text-[18px] text-purple-500">delete_sweep</span>
                <span class="text-text-secondary">Ghost Cleanup Action:</span>
                <span class="font-medium text-ink">{{ item.ghost_cleanup }}</span>
              </div>
              <span class="text-[11px] text-purple-600 dark:text-purple-400 font-mono font-medium">Atomic SQLite Cleanup</span>
            </div>

          </div>
        </div>

      </div>
    </div>
    <template #footer>
      <div class="flex w-full flex-wrap items-center justify-between gap-2">
        <div class="text-xs text-text-secondary">
          <span v-if="repairItems.length > 0">{{ repairItems.length }} planned non-destructive repair{{ repairItems.length > 1 ? 's' : '' }}</span>
        </div>

        <div class="flex items-center gap-3">
          <!-- Re-run Dry Run Button -->
          <button
            @click="fetchDryRun"
            :disabled="isLoading"
            class="btn btn--secondary btn--compact"
            title="Recalculate dry-run repair audit"
          >
            <span class="material-symbols-outlined text-[16px]" :class="{ 'animate-spin': isLoading }">sync</span>
            Re-run dry-run
          </button>

          <!-- Copy Repair Plan Button -->
          <button
            @click="copyRepairPlan"
            :disabled="isLoading || repairItems.length === 0"
            class="btn btn--secondary btn--compact"
            title="Copy JSON repair plan to clipboard"
          >
            <span class="material-symbols-outlined text-[16px]">
              {{ isCopied ? 'done' : 'content_copy' }}
            </span>
            {{ isCopied ? 'Copied Plan!' : 'Copy repair plan' }}
          </button>

          <!-- Export JSON Repair Plan Button -->
          <button
            @click="exportRepairPlan"
            :disabled="isLoading || repairItems.length === 0"
            class="btn btn--primary btn--compact"
            title="Export JSON plan file"
          >
            <span class="material-symbols-outlined text-[16px]">download</span>
            Export JSON repair plan
          </button>

          <!-- Explicitly NO Apply Button Present -->
        </div>

      </div>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import BaseModal from '@/components/ui/BaseModal.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import EmptyState from '@/components/ui/EmptyState.vue';
import AppIcon from '@/components/ui/AppIcon.vue';
import { ICONS } from '@/design/icons';
import { ref, watch } from 'vue';
import { getTidalRepairDryRun } from '@/api/metadata';
import type { DownloadRepairDryRunItem } from '@/api/types';

const props = defineProps<{
  modelValue: boolean;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void;
}>();

const repairItems = ref<DownloadRepairDryRunItem[]>([]);
const isLoading = ref(false);
const errorMessage = ref<string | null>(null);
const isCopied = ref(false);

async function fetchDryRun() {
  isLoading.value = true;
  errorMessage.value = null;
  try {
    const items = await getTidalRepairDryRun();
    repairItems.value = items || [];
  } catch (err) {
    errorMessage.value = typeof err === 'string' ? err : String(err);
  } finally {
    isLoading.value = false;
  }
}

function sanitizeForExport(items: DownloadRepairDryRunItem[]): unknown[] {
  // Strip any unexpected sensitive tokens/credentials if ever present
  return items.map(item => ({
    download_id: item.download_id,
    old_track_id: item.old_track_id,
    new_track_id: item.new_track_id,
    old_path: item.old_path,
    new_path: item.new_path,
    old_title: item.old_title,
    new_title: item.new_title,
    old_artist: item.old_artist,
    new_artist: item.new_artist,
    old_album: item.old_album,
    new_album: item.new_album,
    old_hash: item.old_hash,
    expected_hash_after: item.expected_hash_after,
    flac_operation: item.flac_operation,
    lrc_operation: item.lrc_operation,
    cover_operation: item.cover_operation,
    downloads_update: item.downloads_update,
    ghost_cleanup: item.ghost_cleanup,
    rollback_plan: item.rollback_plan,
    planned_action: item.planned_action,
    confidence: item.confidence,
    provenance: item.provenance,
    no_redownload_confirmed: item.no_redownload_confirmed,
  }));
}

async function copyRepairPlan() {
  try {
    const sanitized = sanitizeForExport(repairItems.value);
    const jsonStr = JSON.stringify(sanitized, null, 2);
    await navigator.clipboard.writeText(jsonStr);
    isCopied.value = true;
    setTimeout(() => {
      isCopied.value = false;
    }, 2000);
  } catch (err) {
    console.error('Failed to copy repair plan:', err);
  }
}

function exportRepairPlan() {
  try {
    const sanitized = sanitizeForExport(repairItems.value);
    const jsonStr = JSON.stringify(sanitized, null, 2);
    const blob = new Blob([jsonStr], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `tidal_repair_dry_run_plan_${new Date().toISOString().slice(0, 10)}.json`;
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
  } catch (err) {
    console.error('Failed to export repair plan:', err);
  }
}

function closeModal() {
  emit('update:modelValue', false);
}

watch(
  () => props.modelValue,
  (newVal) => {
    if (newVal) {
      fetchDryRun();
    }
  },
  { immediate: true }
);
</script>

<style scoped>
.custom-scrollbar::-webkit-scrollbar {
  width: 6px;
}
.custom-scrollbar::-webkit-scrollbar-track {
  background: transparent;
}
.custom-scrollbar::-webkit-scrollbar-thumb {
  background: rgba(156, 163, 175, 0.4);
  border-radius: 3px;
}
.custom-scrollbar::-webkit-scrollbar-thumb:hover {
  background: rgba(156, 163, 175, 0.6);
}
</style>

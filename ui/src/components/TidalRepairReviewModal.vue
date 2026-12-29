<template>
  <BaseModal
    :open="modelValue"
    title="Tidal Metadata & Path Repair"
    subtitle="Review incomplete Tidal downloads and apply metadata and path fixes without re-downloading audio."
    :icon="ICONS.action.tools"
    size="xl"
    :persistent="isExecuting"
    :hide-close="isExecuting"
    @close="closeModal"
  >
    <div class="space-y-4">
      <div class="notice-banner is-info">
        <AppIcon :name="ICONS.status.verified" size="md" class="shrink-0" />
        <span>Nothing changes until you confirm. Audio data is preserved and failed updates roll back automatically.</span>
      </div>

      <div class="space-y-4">
        <!-- Loading State -->
        <div v-if="isLoading" class="py-16 flex flex-col items-center justify-center text-center space-y-3">
          <span class="material-symbols-outlined text-4xl text-accent animate-spin">progress_activity</span>
          <p class="text-sm font-medium text-ink">Scanning Tidal downloads...</p>
          <p class="text-xs text-ink-2">Checking local files and matching canonical library tracks</p>
        </div>

        <!-- Error State -->
        <ErrorMessage
          v-else-if="errorMessage"
          variant="block"
          title="Failed to scan Tidal downloads"
          :message="errorMessage"
          retry-label="Retry scan"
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
          <!-- Live Execution Progress Banner -->
          <div
            v-if="isExecuting"
            class="p-3 rounded-xl bg-accent-tint border border-accent/30 flex items-center justify-between gap-3"
            data-testid="tidal-repair-progress"
          >
            <div class="flex items-center gap-2 text-xs text-ink tabular-nums min-w-0">
              <span class="material-symbols-outlined text-[16px] text-accent animate-spin shrink-0">progress_activity</span>
              <span class="truncate">
                {{
                  executeProgress.total > 0
                    ? `Applying repairs: ${executeProgress.current} / ${executeProgress.total} tracks${executeProgress.title ? ` · ${executeProgress.title}` : ''}`
                    : 'Applying repairs…'
                }}
              </span>
            </div>
          </div>

          <!-- Compact Summary Row -->
          <div class="flex items-center justify-between px-1 gap-2 flex-wrap">
            <span class="text-sm font-semibold text-ink">
              {{ repairItems.length }} {{ repairItems.length === 1 ? 'track' : 'tracks' }} ready to repair
            </span>
            <span class="text-xs font-medium text-ok flex items-center gap-1">
              <span class="material-symbols-outlined text-[16px]" aria-hidden="true">check_circle</span>
              <span>No audio re-download</span>
            </span>
          </div>

          <!-- Track Repair Cards -->
          <div
            v-for="item in repairItems"
            :key="item.download_id"
            class="repair-item-card p-4 rounded-xl bg-surface border border-line space-y-3 transition-colors hover:border-accent/40"
          >
            <!-- Card Header: Track Title, Artist, Plain-Language Confidence -->
            <div class="flex items-center justify-between gap-3 flex-wrap">
              <div class="flex items-baseline gap-2 min-w-0">
                <span class="text-sm font-semibold text-ink truncate">{{ item.new_title }}</span>
                <span class="text-xs text-ink-2 truncate">by {{ item.new_artist }}</span>
              </div>
              <span
                class="text-xs font-medium shrink-0"
                :class="item.confidence >= 0.9 ? 'text-ok' : 'text-warn'"
              >
                {{ confidenceLabel(item.confidence) }}
              </span>
            </div>

            <!-- Two-Column Metadata Comparison -->
            <div class="grid grid-cols-1 md:grid-cols-2 gap-4 p-3 rounded-lg bg-elevated border border-line/60 text-xs">
              <!-- Current -->
              <div class="space-y-1">
                <span class="block text-label-sm font-semibold uppercase tracking-wider text-ink-2">Current</span>
                <div class="space-y-1">
                  <p class="flex items-baseline gap-2">
                    <span class="text-ink-2 w-12 shrink-0">Title</span>
                    <span :class="item.old_title !== item.new_title ? 'text-ink-2 line-through' : 'text-ink'">
                      {{ item.old_title }}
                    </span>
                  </p>
                  <p class="flex items-baseline gap-2">
                    <span class="text-ink-2 w-12 shrink-0">Artist</span>
                    <span :class="item.old_artist !== item.new_artist ? 'text-ink-2 line-through' : 'text-ink'">
                      {{ item.old_artist }}
                    </span>
                  </p>
                  <p class="flex items-baseline gap-2">
                    <span class="text-ink-2 w-12 shrink-0">Album</span>
                    <span :class="item.old_album !== item.new_album ? 'text-ink-2 line-through' : 'text-ink'">
                      {{ item.old_album }}
                    </span>
                  </p>
                </div>
              </div>

              <!-- Updated -->
              <div class="space-y-1 border-t md:border-t-0 md:border-l border-line/60 pt-2 md:pt-0 md:pl-4">
                <span class="block text-label-sm font-semibold uppercase tracking-wider text-ok">Updated</span>
                <div class="space-y-1">
                  <p class="flex items-baseline gap-2">
                    <span class="text-ink-2 w-12 shrink-0">Title</span>
                    <span :class="item.old_title !== item.new_title ? 'text-ok font-medium' : 'text-ink'">
                      {{ item.new_title }}
                    </span>
                  </p>
                  <p class="flex items-baseline gap-2">
                    <span class="text-ink-2 w-12 shrink-0">Artist</span>
                    <span :class="item.old_artist !== item.new_artist ? 'text-ok font-medium' : 'text-ink'">
                      {{ item.new_artist }}
                    </span>
                  </p>
                  <p class="flex items-baseline gap-2">
                    <span class="text-ink-2 w-12 shrink-0">Album</span>
                    <span :class="item.old_album !== item.new_album ? 'text-ok font-medium' : 'text-ink'">
                      {{ item.new_album }}
                    </span>
                  </p>
                </div>
              </div>
            </div>

            <!-- Compact Two-Line Monospaced File Path Change -->
            <div class="px-3 py-2 rounded-lg bg-lowest border border-line/60 font-mono text-xs space-y-1">
              <div class="flex items-start gap-2 text-ink-2">
                <span class="w-20 shrink-0 whitespace-nowrap">Old path:</span>
                <span class="break-all">{{ item.old_path }}</span>
              </div>
              <div class="flex items-start gap-2 text-ok">
                <span class="text-ink-2 w-20 shrink-0 whitespace-nowrap">New path:</span>
                <span class="break-all">{{ item.new_path }}</span>
              </div>
            </div>

            <!-- Progressive Disclosure: Technical Details -->
            <div>
              <button
                type="button"
                class="inline-flex items-center gap-1 text-xs font-medium text-ink-2 hover:text-ink transition-colors"
                :aria-expanded="isDetailsExpanded(item.download_id)"
                :aria-controls="`tidal-repair-details-${item.download_id}`"
                data-testid="tidal-repair-details-toggle"
                @click="toggleDetails(item.download_id)"
              >
                <span
                  class="material-symbols-outlined text-[18px] transition-transform"
                  :class="{ 'rotate-90': isDetailsExpanded(item.download_id) }"
                  aria-hidden="true"
                >chevron_right</span>
                <span>Technical details</span>
              </button>

              <div
                v-if="isDetailsExpanded(item.download_id)"
                :id="`tidal-repair-details-${item.download_id}`"
                data-testid="tidal-repair-details"
                class="mt-2 pt-3 border-t border-line/60 space-y-3 text-xs"
              >
                <div class="flex items-center gap-2 flex-wrap font-mono">
                  <span class="px-2 py-1 rounded bg-elevated text-ink">
                    Download ID: #{{ item.download_id }}
                  </span>
                  <span class="px-2 py-1 rounded bg-info/10 text-info">
                    Track ID: #{{ item.old_track_id }} &rarr; #{{ item.new_track_id }}
                  </span>
                  <span class="px-2 py-1 rounded bg-elevated text-ink-2">
                    Provenance: {{ item.provenance }}
                  </span>
                  <span v-if="item.no_redownload_confirmed" class="px-2 py-1 rounded bg-ok/10 text-ok font-sans font-medium">
                    No-Redownload Guarantee
                  </span>
                </div>

                <div class="grid grid-cols-1 md:grid-cols-2 gap-2">
                  <div class="p-2 rounded-lg bg-elevated border border-line/60 space-y-1">
                    <span class="block text-label-sm font-semibold uppercase tracking-wider text-ink-2">Runtime Input SHA-256</span>
                    <p class="font-mono text-ink break-all">{{ item.old_hash || 'Not Computed' }}</p>
                  </div>
                  <div class="p-2 rounded-lg bg-elevated border border-line/60 space-y-1">
                    <span class="block text-label-sm font-semibold uppercase tracking-wider text-ink-2">FLAC Operation</span>
                    <p class="text-ink break-words">{{ item.flac_operation }}</p>
                  </div>
                  <div class="p-2 rounded-lg bg-elevated border border-line/60 space-y-1">
                    <span class="block text-label-sm font-semibold uppercase tracking-wider text-ink-2">LRC Operation</span>
                    <p class="text-ink break-words">{{ item.lrc_operation }}</p>
                  </div>
                  <div class="p-2 rounded-lg bg-elevated border border-line/60 space-y-1">
                    <span class="block text-label-sm font-semibold uppercase tracking-wider text-ink-2">Cover Operation</span>
                    <p class="text-ink break-words">{{ item.cover_operation }}</p>
                  </div>
                </div>

                <div class="p-2 rounded-lg bg-accent-tint border border-accent/20 flex items-center justify-between gap-3 flex-wrap">
                  <div class="min-w-0">
                    <span class="text-ink-2">Ghost Cleanup Action: </span>
                    <span class="font-medium text-ink break-all">{{ item.ghost_cleanup }}</span>
                  </div>
                  <span class="text-label-sm text-accent font-mono font-medium shrink-0">Atomic SQLite Cleanup</span>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <template #footer>
      <div class="flex w-full flex-wrap items-center justify-between gap-2">
        <div class="text-xs text-ink-2">
          <span v-if="repairItems.length > 0">
            {{ repairItems.length }} repair{{ repairItems.length === 1 ? '' : 's' }} ready to apply
          </span>
        </div>

        <div class="flex items-center gap-2 flex-wrap">
          <!-- Re-run Scan Button -->
          <button
            type="button"
            data-testid="tidal-repair-rescan"
            :disabled="isLoading || isExecuting"
            class="btn btn--secondary btn--compact"
            title="Re-scan Tidal downloads for needed repairs"
            @click="fetchDryRun"
          >
            <span class="material-symbols-outlined text-[16px]" :class="{ 'animate-spin': isLoading }" aria-hidden="true">sync</span>
            Re-run scan
          </button>

          <!-- Copy Repair Plan Button (Secondary) -->
          <button
            type="button"
            data-testid="tidal-repair-copy"
            :disabled="isLoading || isExecuting || repairItems.length === 0"
            class="btn btn--secondary btn--compact"
            title="Copy JSON repair plan to clipboard"
            @click="copyRepairPlan"
          >
            <span class="material-symbols-outlined text-[16px]" aria-hidden="true">
              {{ isCopied ? 'done' : 'content_copy' }}
            </span>
            {{ isCopied ? 'Copied!' : 'Copy repair plan' }}
          </button>

          <!-- Export JSON Button (Secondary) -->
          <button
            type="button"
            data-testid="tidal-repair-export"
            :disabled="isLoading || isExecuting || repairItems.length === 0"
            class="btn btn--secondary btn--compact"
            title="Export repair plan as JSON"
            @click="exportRepairPlan"
          >
            <span class="material-symbols-outlined text-[16px]" aria-hidden="true">download</span>
            Export JSON
          </button>

          <!-- Primary Apply Repairs Button -->
          <button
            type="button"
            data-testid="tidal-repair-apply"
            :disabled="isLoading || isExecuting || repairItems.length === 0"
            class="btn btn--primary btn--compact"
            title="Apply metadata and path repairs with confirmation and automatic rollback"
            @click="applyRepairs"
          >
            <span
              v-if="isExecuting"
              class="material-symbols-outlined text-[16px] animate-spin"
              aria-hidden="true"
            >progress_activity</span>
            {{
              isExecuting
                ? executeProgress.total > 0
                  ? `Applying ${executeProgress.current}/${executeProgress.total}…`
                  : 'Applying repairs…'
                : 'Apply repairs'
            }}
          </button>
        </div>
      </div>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { onUnmounted, ref, watch } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import BaseModal from '@/components/ui/BaseModal.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import EmptyState from '@/components/ui/EmptyState.vue';
import AppIcon from '@/components/ui/AppIcon.vue';
import { ICONS } from '@/design/icons';
import { copyText } from '@/utils/clipboard';
import { applyTidalRepairPlan, getTidalRepairDryRun } from '@/api/metadata';
import { TauriEvents } from '@/api/tauri';
import type { DownloadRepairDryRunItem } from '@/api/types';
import { confirm, useToast } from '@/composables/useToast';
import { formatActionError } from '@/composables/useActionError';

interface TidalRepairProgressPayload {
  current: number;
  total: number;
  download_id?: number | null;
  title?: string | null;
}

const props = defineProps<{
  modelValue: boolean;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void;
}>();

const toast = useToast();

const repairItems = ref<DownloadRepairDryRunItem[]>([]);
const isLoading = ref(false);
const isExecuting = ref(false);
const errorMessage = ref<string | null>(null);
const isCopied = ref(false);
const expandedDetails = ref<Set<number>>(new Set());
const executeProgress = ref<{ current: number; total: number; title: string }>({
  current: 0,
  total: 0,
  title: '',
});
const activeUnlisteners = new Set<UnlistenFn>();

onUnmounted(() => {
  for (const unlisten of activeUnlisteners) {
    unlisten();
  }
  activeUnlisteners.clear();
});

function isDetailsExpanded(downloadId: number): boolean {
  return expandedDetails.value.has(downloadId);
}

function toggleDetails(downloadId: number) {
  const next = new Set(expandedDetails.value);
  if (next.has(downloadId)) {
    next.delete(downloadId);
  } else {
    next.add(downloadId);
  }
  expandedDetails.value = next;
}

function confidenceLabel(confidence: number): string {
  if (confidence >= 0.9) return 'High confidence';
  if (confidence >= 0.7) return 'Medium confidence';
  return 'Needs review';
}

async function fetchDryRun() {
  isLoading.value = true;
  errorMessage.value = null;
  try {
    const items = await getTidalRepairDryRun();
    repairItems.value = items || [];
    expandedDetails.value = new Set();
  } catch (err) {
    errorMessage.value = formatActionError(err);
  } finally {
    isLoading.value = false;
  }
}

function sanitizeForExport(items: DownloadRepairDryRunItem[]): unknown[] {
  // Strip any unexpected sensitive tokens/credentials if ever present
  return items.map((item) => ({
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
    await copyText(jsonStr);
    isCopied.value = true;
    toast.success('Repair plan copied to clipboard');
    setTimeout(() => {
      isCopied.value = false;
    }, 2000);
  } catch (err) {
    toast.error('Failed to copy repair plan', formatActionError(err));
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
    toast.success('Repair plan exported as JSON');
  } catch (err) {
    toast.error('Failed to export repair plan', formatActionError(err));
  }
}

async function applyRepairs() {
  if (repairItems.value.length === 0 || isExecuting.value) return;

  const count = repairItems.value.length;
  const confirmed = await confirm(
    `Apply metadata and path repairs to ${count} Tidal track${count === 1 ? '' : 's'}? Existing audio data will not be re-downloaded, and any failed update will roll back automatically.`,
    {
      title: 'Apply Tidal Repairs',
      variant: 'warning',
    },
  );
  if (confirmed !== true) return;

  isExecuting.value = true;
  executeProgress.value = { current: 0, total: count, title: '' };
  let unlisten: UnlistenFn | null = null;

  try {
    unlisten = await listen<TidalRepairProgressPayload>(
      TauriEvents.TIDAL_REPAIR_PROGRESS,
      (event) => {
        const payload = event.payload;
        executeProgress.value = {
          current: payload.current,
          total: payload.total,
          title: payload.title || '',
        };
      },
    );
    activeUnlisteners.add(unlisten);

    const report = await applyTidalRepairPlan(repairItems.value, true);

    if (report.failed > 0 && report.applied > 0) {
      toast.warning(
        `Repaired ${report.applied} of ${report.total} tracks`,
        `${report.failed} failed and rolled back${report.errors[0] ? ` · ${report.errors[0]}` : ''}`,
      );
    } else if (report.failed > 0) {
      toast.error(
        `Failed to repair ${report.failed} track${report.failed === 1 ? '' : 's'}`,
        report.errors[0] || 'Check Repair History for details.',
      );
    } else {
      toast.success(
        `Repaired ${report.applied} track${report.applied === 1 ? '' : 's'}`,
        'Results have been recorded in Repair History.',
      );
    }

    await fetchDryRun();
  } catch (err) {
    toast.error('Tidal repair failed', formatActionError(err));
  } finally {
    if (unlisten) {
      activeUnlisteners.delete(unlisten);
      unlisten();
    }
    isExecuting.value = false;
  }
}

function closeModal() {
  if (isExecuting.value) return;
  emit('update:modelValue', false);
}

watch(
  () => props.modelValue,
  (newVal) => {
    if (newVal) {
      fetchDryRun();
    }
  },
  { immediate: true },
);
</script>

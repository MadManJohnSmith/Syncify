<template>
  <div v-if="modelValue" class="fixed inset-0 z-50 flex items-center justify-center p-4 bg-black/60 backdrop-blur-xs animate-in fade-in duration-200">
    <div class="bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark rounded-2xl w-full max-w-4xl max-h-[90vh] flex flex-col shadow-2xl overflow-hidden">

      <div class="px-6 py-4 border-b border-gray-200 dark:border-border-dark flex items-center justify-between shrink-0 bg-gray-50/50 dark:bg-surface-highlight/30">
        <div class="flex items-center gap-3">
          <div class="w-10 h-10 rounded-xl bg-primary/10 text-primary flex items-center justify-center">
            <span class="material-symbols-outlined text-[24px]">undo</span>
          </div>
          <div>
            <h2 class="text-lg font-bold text-gray-900 dark:text-white">Restore Files Renamed With a MusicBrainz ID</h2>
            <p class="text-xs text-text-secondary">A past bug renamed some files to <code>NN - Title [id].ext</code>. Review the proposed names; the sibling .lrc files follow.</p>
          </div>
        </div>
        <button
          @click="closeModal"
          class="p-2 text-gray-400 hover:text-gray-600 dark:hover:text-white rounded-lg hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors"
          title="Close"
        >
          <span class="material-symbols-outlined text-[20px]">close</span>
        </button>
      </div>

      <div class="px-6 py-3 bg-amber-500/10 dark:bg-amber-500/15 border-b border-amber-500/20 flex items-center gap-2.5 text-amber-800 dark:text-amber-300 text-xs font-medium shrink-0">
        <span class="material-symbols-outlined text-[20px] text-amber-600 dark:text-amber-400 shrink-0">shield</span>
        <span>Nothing changes until you confirm. Each rename is verified with SHA-256 and undone if any step fails; the library database is never left pointing at a missing file.</span>
      </div>

      <div class="p-6 flex-1 overflow-y-auto space-y-4">
        <div v-if="isLoading" class="py-16 flex flex-col items-center justify-center text-center space-y-3">
          <span class="material-symbols-outlined text-4xl text-primary animate-spin">progress_activity</span>
          <p class="text-sm font-medium text-gray-900 dark:text-white">Looking for renamed files...</p>
        </div>

        <div v-else-if="errorMessage" class="p-6 rounded-xl bg-red-500/10 border border-red-500/30 text-center space-y-2">
          <h4 class="text-sm font-bold text-red-600 dark:text-red-400">Could not compute the list</h4>
          <p class="text-xs text-red-700 dark:text-red-300 font-mono break-all">{{ errorMessage }}</p>
        </div>

        <div v-else-if="!items.length" class="py-16 flex flex-col items-center justify-center text-center space-y-3">
          <span class="material-symbols-outlined text-4xl text-green-500">task_alt</span>
          <h4 class="text-sm font-bold text-gray-900 dark:text-white">No renamed files found</h4>
          <p class="text-xs text-text-secondary">No file in your library carries a MusicBrainz ID in its name.</p>
        </div>

        <template v-else>
          <div v-if="plan && plan.errors.length > 0" class="p-4 rounded-xl bg-red-500/10 border border-red-500/30 space-y-1">
            <p v-for="(err, idx) in plan.errors" :key="idx" class="text-xs text-red-700 dark:text-red-300 font-mono break-all">{{ err }}</p>
          </div>

          <div
            v-for="item in items"
            :key="item.download_id"
            class="p-4 rounded-xl bg-gray-50 dark:bg-surface-highlight border border-gray-200 dark:border-border-dark space-y-3"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <p class="text-sm font-semibold text-gray-900 dark:text-white truncate" :title="item.track_title">{{ item.track_title || '(untitled)' }}</p>
                <p class="text-[11px] text-text-secondary">Track #{{ item.track_id }} · matched by {{ item.evidence.join(', ') }}</p>
              </div>
              <span class="px-2.5 py-0.5 text-[10px] font-semibold rounded-full border shrink-0" :class="statusBadgeClass(item.status)">
                {{ statusLabel(item.status) }}
              </span>
            </div>

            <div v-if="item.status === 'db_only'" class="text-xs text-text-secondary">
              The file already has its normal name; only the stale ID stored for it will be cleared.
            </div>
            <div v-else class="grid md:grid-cols-2 gap-2.5">
              <div class="p-2.5 rounded-lg bg-white dark:bg-surface-dark border border-gray-200/60 dark:border-border-dark/60 space-y-1">
                <span class="font-bold text-text-secondary uppercase tracking-wider text-[10px]">Current name</span>
                <p class="text-xs text-gray-800 dark:text-gray-200 font-mono break-all">{{ item.current_audio_path }}</p>
                <p v-if="item.current_lrc_path" class="text-xs text-gray-800 dark:text-gray-200 font-mono break-all">{{ item.current_lrc_path }}</p>
              </div>
              <div class="p-2.5 rounded-lg bg-primary/5 border border-primary/20 space-y-1">
                <span class="font-bold text-primary uppercase tracking-wider text-[10px]">Restored name</span>
                <p class="text-xs text-gray-900 dark:text-white font-mono break-all">{{ item.target_audio_path }}</p>
                <p v-if="item.target_lrc_path" class="text-xs text-gray-900 dark:text-white font-mono break-all">{{ item.target_lrc_path }}</p>
              </div>
            </div>

            <div v-if="item.status === 'conflict_target_exists'" class="text-xs text-amber-700 dark:text-amber-300">
              A file with the restored name already exists, so this one is left alone.
            </div>
            <div v-if="item.rollback_state" class="p-2.5 rounded-lg bg-red-500/5 border border-red-500/20">
              <p class="text-xs text-red-700 dark:text-red-300 font-mono break-all">{{ item.rollback_state }}</p>
            </div>
          </div>
        </template>
      </div>

      <div class="px-6 py-4 border-t border-gray-200 dark:border-border-dark flex items-center justify-between shrink-0 bg-gray-50/50 dark:bg-surface-highlight/30">
        <div class="text-xs text-text-secondary">
          <span v-if="readyCount > 0">{{ readyCount }} file{{ readyCount > 1 ? 's' : '' }} ready to restore</span>
          <span v-else-if="items.length > 0">Nothing is ready to restore</span>
        </div>
        <div class="flex items-center gap-3">
          <button
            @click="fetchPlan"
            :disabled="isLoading || isExecuting"
            class="px-4 py-2 bg-gray-100 dark:bg-surface-highlight hover:bg-gray-200 text-gray-800 dark:text-gray-200 text-xs font-medium rounded-lg transition-colors disabled:opacity-50"
          >
            Re-scan
          </button>
          <button
            @click="applyRestore"
            :disabled="isLoading || isExecuting || readyCount === 0"
            class="px-4 py-2 bg-primary hover:bg-primary-hover text-on-accent text-xs font-medium rounded-lg transition-colors disabled:opacity-50"
          >
            {{ isExecuting ? 'Restoring...' : 'Restore names' }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { confirm, useToast } from '@/composables/useToast';
import { executeUuidRenameRevert, planUuidRenameRevert } from '@/api/metadata';
import type { UuidRenameRevertReport } from '@/api/types';

const props = defineProps<{ modelValue: boolean }>();
const emit = defineEmits<{ (e: 'update:modelValue', value: boolean): void }>();

const toast = useToast();
const plan = ref<UuidRenameRevertReport | null>(null);
const isLoading = ref(false);
const isExecuting = ref(false);
const errorMessage = ref<string | null>(null);

const items = computed(() => plan.value?.items ?? []);
const readyCount = computed(
  () => items.value.filter((item) => item.status === 'ready' || item.status === 'db_only').length
);

function closeModal() {
  emit('update:modelValue', false);
}

function statusLabel(status: string): string {
  switch (status) {
    case 'ready':
      return 'Ready';
    case 'db_only':
      return 'Database only';
    case 'restored':
      return 'Restored';
    case 'conflict_target_exists':
      return 'Name already taken';
    case 'file_not_found':
      return 'File not found';
    case 'repair_input_changed':
      return 'Changed since review';
    case 'failed':
      return 'Failed (rolled back)';
    default:
      return status;
  }
}

function statusBadgeClass(status: string): string {
  switch (status) {
    case 'restored':
      return 'bg-green-500/10 text-green-600 dark:text-green-400 border-green-500/20';
    case 'conflict_target_exists':
    case 'repair_input_changed':
      return 'bg-amber-500/10 text-amber-600 dark:text-amber-400 border-amber-500/20';
    case 'file_not_found':
    case 'failed':
      return 'bg-red-500/10 text-red-600 dark:text-red-400 border-red-500/20';
    default:
      return 'bg-blue-500/10 text-blue-600 dark:text-blue-400 border-blue-500/20';
  }
}

async function fetchPlan() {
  isLoading.value = true;
  errorMessage.value = null;
  try {
    plan.value = await planUuidRenameRevert();
  } catch (err) {
    plan.value = null;
    errorMessage.value = typeof err === 'string' ? err : String(err);
  } finally {
    isLoading.value = false;
  }
}

async function applyRestore() {
  const current = plan.value;
  if (!current || readyCount.value === 0) {
    toast.error('Nothing to restore', 'Re-scan to refresh the list');
    return;
  }
  const confirmed = await confirm(
    `Rename ${readyCount.value} file${readyCount.value > 1 ? 's' : ''} back to ${readyCount.value > 1 ? 'their' : 'its'} original name${readyCount.value > 1 ? 's' : ''} and update the library database? Anything that fails is put back as it was.`,
    { title: 'Restore File Names', variant: 'warning' }
  );
  if (confirmed !== true) return;

  isExecuting.value = true;
  try {
    const report = await executeUuidRenameRevert(current, true);
    if (report.errors.length > 0) {
      toast.warning(
        `Restored ${report.total_restored} of ${report.total_candidates} files`,
        report.errors[0]
      );
    } else {
      toast.success(`Restored ${report.total_restored} of ${report.total_candidates} files`, '');
    }
    await fetchPlan();
  } catch (err) {
    toast.error('Restoring the names failed', typeof err === 'string' ? err : String(err));
  } finally {
    isExecuting.value = false;
  }
}

watch(
  () => props.modelValue,
  (open) => {
    if (open) {
      plan.value = null;
      fetchPlan();
    }
  },
  { immediate: true }
);
</script>

<template>
  <BaseModal
    :open="modelValue"
    title="Restore Files Renamed With a MusicBrainz ID"
    subtitle="A past bug renamed some files to “NN - Title [id].ext”. Review the proposed names; the sibling .lrc files follow."
    :icon="ICONS.action.undo"
    size="xl"
    :persistent="isExecuting"
    @close="closeModal"
  >
    <div class="space-y-4">
    <div class="notice-banner is-warn">
      <AppIcon :name="ICONS.status.verified" size="md" class="shrink-0" />
      <span>Nothing changes until you confirm. Each rename is verified with SHA-256 and undone if any step fails; the library database is never left pointing at a missing file.</span>
    </div>
    <div class="space-y-4">
      <div v-if="isLoading" class="py-16 flex flex-col items-center justify-center text-center space-y-3">
        <span class="material-symbols-outlined text-4xl text-accent animate-spin">progress_activity</span>
        <p class="text-sm font-medium text-ink">Looking for renamed files...</p>
      </div>

      <ErrorMessage v-else-if="errorMessage" title="Could not compute the list" :message="errorMessage" />

      <EmptyState
        v-else-if="!items.length"
        :icon="ICONS.status.ready"
        title="No renamed files found"
        hint="No file in your library carries a MusicBrainz ID in its name."
      />

      <template v-else>
        <div v-if="plan && plan.errors.length > 0" class="p-4 rounded-xl bg-red-500/10 border border-red-500/30 space-y-1">
          <p v-for="(err, idx) in plan.errors" :key="idx" class="text-xs text-red-700 dark:text-red-300 font-mono break-all">{{ err }}</p>
        </div>

        <div
          v-for="item in items"
          :key="item.download_id"
          class="p-4 rounded-xl bg-elevated border border-line space-y-3"
        >
          <div class="flex items-start justify-between gap-3">
            <div class="min-w-0">
              <p class="text-sm font-semibold text-ink truncate" :title="item.track_title">{{ item.track_title || '(untitled)' }}</p>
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
            <div class="p-2.5 rounded-lg bg-surface border border-gray-200/60 dark:border-border-dark/60 space-y-1">
              <span class="font-bold text-text-secondary uppercase tracking-wider text-[10px]">Current name</span>
              <p class="text-xs text-ink font-mono break-all">{{ item.current_audio_path }}</p>
              <p v-if="item.current_lrc_path" class="text-xs text-ink font-mono break-all">{{ item.current_lrc_path }}</p>
            </div>
            <div class="p-2.5 rounded-lg bg-accent-tint border border-primary/20 space-y-1">
              <span class="font-bold text-accent uppercase tracking-wider text-[10px]">Restored name</span>
              <p class="text-xs text-ink font-mono break-all">{{ item.target_audio_path }}</p>
              <p v-if="item.target_lrc_path" class="text-xs text-ink font-mono break-all">{{ item.target_lrc_path }}</p>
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
    </div>
    <template #footer>
      <div class="flex w-full flex-wrap items-center justify-between gap-2">
        <div class="text-xs text-text-secondary">
          <span v-if="readyCount > 0">{{ readyCount }} file{{ readyCount > 1 ? 's' : '' }} ready to restore</span>
          <span v-else-if="items.length > 0">Nothing is ready to restore</span>
        </div>
        <div class="flex items-center gap-3">
          <button
            @click="fetchPlan"
            :disabled="isLoading || isExecuting"
            class="btn btn--secondary btn--compact"
          >
            Re-scan
          </button>
          <button
            @click="applyRestore"
            :disabled="isLoading || isExecuting || readyCount === 0"
            class="btn btn--primary btn--compact"
          >
            {{ isExecuting ? 'Restoring...' : 'Restore names' }}
          </button>
        </div>
      </div>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { confirm, useToast } from '@/composables/useToast';
import { executeUuidRenameRevert, planUuidRenameRevert } from '@/api/metadata';
import type { UuidRenameRevertReport } from '@/api/types';
import BaseModal from '@/components/ui/BaseModal.vue';
import AppIcon from '@/components/ui/AppIcon.vue';
import EmptyState from '@/components/ui/EmptyState.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import { ICONS } from '@/design/icons';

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

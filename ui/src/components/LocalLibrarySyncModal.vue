<template>
  <BaseModal
    :open="modelValue"
    title="Local Library Sync"
    subtitle="Scan a music folder, skip duplicates and score its metadata."
    :icon="ICONS.system.storage"
    size="lg"
    @close="handleClose"
  >
    <div class="space-y-4">
      <ErrorMessage
        v-if="error"
        variant="inline"
        :title="error"
        secondary-label="Dismiss"
        @secondary="error = null"
      />
      <div class="flex flex-col gap-4">
        <!-- Directory path input -->
        <div class="flex flex-col gap-2">
          <label :for="directoryInputId" class="form-label">
            Music Folder Path
          </label>
          <div class="flex items-center gap-2">
            <input
              :id="directoryInputId"
              v-model="directoryPath"
              type="text"
              placeholder="Choose a folder or paste its path"
              :disabled="isSyncing"
              class="form-field flex-1 font-mono"
            />
            <button
              type="button"
              data-testid="local-folder-picker"
              :disabled="isSyncing"
              class="btn btn--secondary shrink-0"
              @click="chooseDirectory"
            >Choose folder</button>
          </div>
        </div>

        <!-- Options -->
        <div class="flex flex-col gap-3 p-4 rounded-xl bg-elevated border border-line">
          <label class="form-check text-ink">
            <input
              v-model="recursive"
              type="checkbox"
              :disabled="isSyncing"
            />
            Scan subdirectories recursively
          </label>
          <label class="form-check text-ink">
            <input
              v-model="autoResolveDuplicates"
              type="checkbox"
              data-testid="local-auto-resolve-checkbox"
              :disabled="isSyncing"
            />
            Auto-resolve duplicate clusters
          </label>
          <div
            class="notice-banner is-warn"
            role="note"
            data-testid="local-sync-scope-warning"
          >
            <span class="material-symbols-outlined text-[18px] shrink-0 mt-0.5" aria-hidden="true">warning</span>
            <span>
              Applies to your entire library, not only this folder. Existing duplicate clusters across all connected services will be merged automatically.
            </span>
          </div>
        </div>

        <!-- Live Progress Panel -->
        <div
          v-if="isSyncing"
          class="p-4 rounded-xl bg-elevated border border-line flex flex-col gap-3"
          data-testid="local-sync-progress-panel"
        >
          <div class="flex items-center justify-between gap-4">
            <span class="text-sm font-semibold text-ink">{{ progressHeadline }}</span>
            <span class="text-xs font-mono text-info tabular-nums" data-testid="local-sync-progress-summary">
              {{ progressSummary }}
            </span>
          </div>

          <ProgressBar
            :value="progressPercent"
            :indeterminate="!hasDeterminateProgress"
            tone="info"
            size="sm"
            label="Local library sync progress"
            track-testid="local-sync-progress-bar"
          />

          <div class="flex flex-wrap items-center justify-between gap-2 pt-1 text-xs font-mono tabular-nums">
            <span class="inline-flex items-center gap-2 text-ink">
              <span class="w-2 h-2 rounded-full bg-info" aria-hidden="true" />
              {{ (progress?.scanned ?? 0).toLocaleString() }} Scanned
            </span>
            <span class="inline-flex items-center gap-2 text-ink">
              <span class="w-2 h-2 rounded-full bg-ok" aria-hidden="true" />
              {{ (progress?.imported ?? 0).toLocaleString() }} Imported
            </span>
            <span class="inline-flex items-center gap-2 text-ink-2">
              <span class="w-2 h-2 rounded-full bg-warn" aria-hidden="true" />
              {{ (progress?.duplicates_matched ?? 0).toLocaleString() }} Streaming Linked
            </span>
            <span class="inline-flex items-center gap-2 text-ink-2">
              <span class="w-2 h-2 rounded-full bg-ink-2" aria-hidden="true" />
              {{ (progress?.duplicates_skipped ?? 0).toLocaleString() }} Skipped
            </span>
          </div>
        </div>

        <!-- Sync Result Panel -->
        <div
          v-else-if="lastReport"
          class="p-4 rounded-xl bg-accent-tint border border-accent/20 flex flex-col gap-3"
          data-testid="local-sync-report-panel"
        >
          <div class="flex items-center justify-between gap-3 text-xs font-bold text-ink">
            <span class="flex items-center gap-2" :class="reportAccentClass">
              <span
                class="material-symbols-outlined text-[16px]"
                :class="reportIconClass"
                data-testid="local-report-icon"
              >{{ reportIconName }}</span>
              {{ reportTitle }}
            </span>
            <span class="text-ink-2 font-normal font-mono truncate">{{ lastReport.directory }}</span>
          </div>

          <div class="grid grid-cols-2 sm:grid-cols-4 gap-2 text-center pt-1">
            <div class="p-2 rounded-lg bg-surface border border-line">
              <div class="text-lg font-bold text-ink tabular-nums">{{ lastReport.total_scanned }}</div>
              <div class="text-xs text-ink-2 uppercase tracking-wide">Files Scanned</div>
            </div>
            <div class="p-2 rounded-lg bg-surface border border-line">
              <div class="text-lg font-bold text-ok tabular-nums">{{ lastReport.imported }}</div>
              <div class="text-xs text-ink-2 uppercase tracking-wide">Imported</div>
            </div>
            <div class="p-2 rounded-lg bg-surface border border-line">
              <div class="text-lg font-bold text-warn tabular-nums">{{ lastReport.duplicates_matched }}</div>
              <div class="text-xs text-ink-2 uppercase tracking-wide">Streaming Linked</div>
            </div>
            <div class="p-2 rounded-lg bg-surface border border-line">
              <div class="text-lg font-bold text-info tabular-nums">{{ lastReport.duplicates_skipped }}</div>
              <div class="text-xs text-ink-2 uppercase tracking-wide">Skipped Existing</div>
            </div>
          </div>

          <div
            v-if="lastReport.errors && lastReport.errors.length > 0"
            class="flex flex-col gap-2 pt-1"
            data-testid="local-sync-errors-section"
          >
            <div class="flex items-center justify-between gap-2">
              <span class="text-sm font-semibold text-error">
                {{ lastReport.success ? 'Notices' : 'Errors' }} ({{ lastReport.errors.length }})
              </span>
              <button
                type="button"
                class="btn btn--secondary btn--compact"
                data-testid="copy-sync-errors"
                @click="copyErrors"
              >
                <AppIcon :name="ICONS.action.copy" size="xs" />
                {{ copiedErrors ? 'Copied' : 'Copy errors' }}
              </button>
            </div>
            <ul
              class="max-h-40 overflow-y-auto space-y-2 p-3 rounded-lg bg-surface border border-line text-sm text-error select-text"
              data-testid="local-sync-error-list"
            >
              <li
                v-for="(item, index) in lastReport.errors"
                :key="`${index}-${item}`"
                class="break-words leading-snug"
              >
                {{ item }}
              </li>
            </ul>
          </div>
        </div>
      </div>
    </div>

    <template #footer>
      <template v-if="isSyncing">
        <button
          type="button"
          class="btn btn--ghost text-error"
          :disabled="isCancelling"
          data-testid="local-sync-cancel-btn"
          @click="handleCancelSync"
        >
          {{ isCancelling ? 'Cancelling…' : 'Cancel Sync' }}
        </button>
        <button
          type="button"
          class="btn btn--primary"
          data-testid="local-sync-background-btn"
          @click="handleClose"
        >
          Run in background
        </button>
      </template>
      <template v-else>
        <button
          type="button"
          class="btn btn--secondary"
          data-testid="local-sync-close-btn"
          @click="handleClose"
        >
          {{ lastReport ? 'Done' : 'Cancel' }}
        </button>
        <button
          type="button"
          :disabled="!directoryPath.trim()"
          class="btn btn--primary"
          data-testid="local-sync-start-btn"
          @click="handleStartSync"
        >
          <AppIcon :name="ICONS.sync.sync" size="sm" />
          Start Sync
        </button>
      </template>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from 'vue';
import { open } from '@tauri-apps/plugin-dialog';
import BaseModal from '@/components/ui/BaseModal.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import AppIcon from '@/components/ui/AppIcon.vue';
import ProgressBar from '@/components/ui/ProgressBar.vue';
import { ICONS } from '@/design/icons';
import { type LocalSyncReport } from '../api/library';
import { useLocalLibrarySync } from '@/composables/useLocalLibrarySync';
import { formatActionError } from '@/composables/useActionError';
import { nextFormId } from '@/utils/formId';

const directoryInputId = nextFormId('local-library-path');

defineProps<{
  modelValue: boolean;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void;
  (e: 'sync-completed', report: LocalSyncReport): void;
}>();

const {
  directoryPath,
  recursive,
  autoResolveDuplicates,
  isSyncing,
  isCancelling,
  progress,
  progressPercent,
  hasDeterminateProgress,
  lastReport,
  error,
  startLocalSync,
  cancelLocalSync,
} = useLocalLibrarySync();

const copiedErrors = ref(false);
let copyResetTimer: ReturnType<typeof setTimeout> | null = null;

const progressHeadline = computed(() => {
  if (isCancelling.value) return 'Cancelling Local Library Sync…';
  switch (progress.value?.phase) {
    case 'scanning':
      return 'Scanning Local Library';
    case 'resolving':
      return 'Resolving Duplicate Clusters';
    default:
      return 'Importing Local Library';
  }
});

const progressSummary = computed(() => {
  const p = progress.value;
  if (p && p.total > 0) {
    return `${p.processed.toLocaleString()} / ${p.total.toLocaleString()} files · ${progressPercent.value}%`;
  }
  if (p && p.scanned > 0) {
    return `${p.scanned.toLocaleString()} files found`;
  }
  return 'Preparing…';
});

const reportTitle = computed(() => {
  if (lastReport.value?.cancelled) return 'Sync Cancelled';
  return 'Sync Report';
});

const reportIconName = computed(() => {
  if (lastReport.value?.cancelled) return 'cancel';
  return lastReport.value?.success ? 'check_circle' : 'error';
});

const reportIconClass = computed(() => {
  if (lastReport.value?.cancelled) return 'text-warn';
  return lastReport.value?.success ? '' : 'text-error';
});

const reportAccentClass = computed(() => {
  if (lastReport.value?.cancelled) return 'text-warn';
  return 'text-accent-ink';
});

function handleClose() {
  emit('update:modelValue', false);
}

async function chooseDirectory() {
  try {
    const selected = await open({ directory: true, multiple: false, title: 'Select Music Library Folder' });
    if (typeof selected === 'string') directoryPath.value = selected;
  } catch (e: unknown) {
    error.value = `Could not open folder picker: ${formatActionError(e)}`;
  }
}

async function handleStartSync() {
  if (!directoryPath.value.trim() || isSyncing.value) return;
  await startLocalSync((report) => {
    emit('sync-completed', report);
  });
}

async function handleCancelSync() {
  await cancelLocalSync();
}

async function copyErrors() {
  const errors = lastReport.value?.errors;
  if (!errors || errors.length === 0) return;
  try {
    await navigator.clipboard?.writeText(errors.join('\n'));
    copiedErrors.value = true;
    if (copyResetTimer) clearTimeout(copyResetTimer);
    copyResetTimer = setTimeout(() => {
      copiedErrors.value = false;
      copyResetTimer = null;
    }, 2000);
  } catch (e: unknown) {
    error.value = `Could not copy errors: ${formatActionError(e)}`;
  }
}

onBeforeUnmount(() => {
  if (copyResetTimer) {
    clearTimeout(copyResetTimer);
    copyResetTimer = null;
  }
});
</script>

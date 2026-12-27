<template>
  <BaseModal
    :open="modelValue"
    title="Local Library Sync"
    subtitle="Scan a music folder, skip duplicates and score its metadata."
    :icon="ICONS.system.storage"
    size="lg"
    :persistent="isSyncing"
    @close="handleClose"
  >
    <div class="space-y-4">
      <ErrorMessage
        v-if="error"
        variant="inline"
        :title="error"
        secondary-label="Dismiss"
        @secondary="error = null" />
      <div class="flex flex-col gap-5">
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
              class="form-field flex-1" />
            <button
              type="button"
              data-testid="local-folder-picker"
              :disabled="isSyncing"
              class="btn btn--secondary"
              @click="chooseDirectory"
            >Choose folder</button>
          </div>
        </div>

        <!-- Options -->
        <div class="flex flex-col sm:flex-row gap-4 p-3.5 rounded-xl bg-elevated border border-line text-xs">
          <label class="form-check text-ink">
            <input
              type="checkbox"
              v-model="recursive"
              :disabled="isSyncing" />
            Scan subdirectories recursively
          </label>
          <label class="form-check text-ink">
            <input
              type="checkbox"
              v-model="autoResolveDuplicates"
              :disabled="isSyncing" />
            Auto-resolve duplicate clusters
          </label>
        </div>

        <!-- Sync Progress / Result Panel -->
        <div v-if="lastReport" class="p-4 rounded-xl bg-accent-tint border border-accent/20 flex flex-col gap-2.5">
          <div class="flex items-center justify-between text-xs font-bold text-ink">
            <span class="flex items-center gap-2 text-accent">
              <span
                class="material-symbols-outlined text-[16px]"
                :class="lastReport.success ? '' : 'text-error'"
                data-testid="local-report-icon"
              >{{ lastReport.success ? 'check_circle' : 'error' }}</span>
              Sync Report
            </span>
            <span class="text-ink-2 font-normal">{{ lastReport.directory }}</span>
          </div>

          <div class="grid grid-cols-2 sm:grid-cols-4 gap-2 text-center pt-1">
            <div class="p-2 rounded-lg bg-surface border border-line">
              <div class="text-lg font-bold text-ink">{{ lastReport.total_scanned }}</div>
              <div class="text-[10px] text-ink-2 uppercase tracking-wide">Files Scanned</div>
            </div>
            <div class="p-2 rounded-lg bg-surface border border-line">
              <div class="text-lg font-bold text-ok">{{ lastReport.imported }}</div>
              <div class="text-[10px] text-ink-2 uppercase tracking-wide">Imported</div>
            </div>
            <div class="p-2 rounded-lg bg-surface border border-line">
              <div class="text-lg font-bold text-warn">{{ lastReport.duplicates_matched }}</div>
              <div class="text-[10px] text-ink-2 uppercase tracking-wide">Streaming Linked</div>
            </div>
            <div class="p-2 rounded-lg bg-surface border border-line">
              <div class="text-lg font-bold text-info">{{ lastReport.duplicates_skipped }}</div>
              <div class="text-[10px] text-ink-2 uppercase tracking-wide">Skipped Existing</div>
            </div>
          </div>

          <div v-if="lastReport.errors && lastReport.errors.length > 0" class="text-[11px] text-error">
            <span class="font-semibold">{{ lastReport.success ? 'Notices:' : 'Errors:' }}</span> {{ lastReport.errors.join('; ') }}
          </div>
        </div>
      </div>
    </div>
    <template #footer>
      <button type="button" :disabled="isSyncing" class="btn btn--secondary" @click="handleClose">Cancel</button>
      <button
        @click="handleStartSync"
        :disabled="isSyncing || !directoryPath.trim()"
        class="btn btn--primary"
      >
        <AppIcon :name="isSyncing ? ICONS.status.loading : ICONS.sync.sync" size="sm" :class="{ 'animate-spin': isSyncing }" />
        {{ isSyncing ? 'Syncing Local Library...' : 'Start Sync' }}
      </button>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import BaseModal from '@/components/ui/BaseModal.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import AppIcon from '@/components/ui/AppIcon.vue';
import { ICONS } from '@/design/icons';
import { ref } from 'vue';
import { open } from '@tauri-apps/plugin-dialog';
import { syncLocalLibrary, type LocalSyncReport } from '../api/library';
import { nextFormId } from '@/utils/formId';

const directoryInputId = nextFormId('local-library-path');

const props = defineProps<{
  modelValue: boolean;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void;
  (e: 'sync-completed', report: LocalSyncReport): void;
}>();

const directoryPath = ref('');
const recursive = ref(true);
const autoResolveDuplicates = ref(false);
const isSyncing = ref(false);
const error = ref<string | null>(null);
const lastReport = ref<LocalSyncReport | null>(null);

function handleClose() {
  if (isSyncing.value) return;
  emit('update:modelValue', false);
}

async function chooseDirectory() {
  try {
    const selected = await open({ directory: true, multiple: false, title: 'Select Music Library Folder' });
    if (typeof selected === 'string') directoryPath.value = selected;
  } catch (e) {
    error.value = `Could not open folder picker: ${String(e)}`;
  }
}

async function handleStartSync() {
  if (!directoryPath.value.trim()) return;

  isSyncing.value = true;
  error.value = null;

  try {
    const report = await syncLocalLibrary(directoryPath.value.trim(), {
      recursive: recursive.value,
      autoResolveDuplicates: autoResolveDuplicates.value,
    });

    lastReport.value = report;
    if (report.success) {
      emit('sync-completed', report);
    } else if (report.errors.length > 0) {
      error.value = report.errors[0];
    }
  } catch (e: any) {
    error.value = e?.message || String(e);
  } finally {
    isSyncing.value = false;
  }
}
</script>

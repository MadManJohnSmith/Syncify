<template>
  <BaseModal
    :open="modelValue"
    title="Applied Repairs History"
    subtitle="Read-only log of past library repairs and rollback outcomes."
    :icon="ICONS.status.history"
    size="xl"
    @close="closeModal"
  >
    <div class="space-y-4">
      <section class="filter-card">
        <div class="filter-card__group flex-1">
          <div class="filter-search flex-1">
            <AppIcon :name="ICONS.library.filter" size="xs" class="filter-search__icon" />
            <input
              v-model="searchQuery"
              type="text"
              placeholder="Search by track, path, or ID..."
              aria-label="Search repair history"
              class="filter-field"
            />
          </div>
          <select v-model="filterResult" class="filter-field" aria-label="Filter by result">
            <option value="all">All Results</option>
            <option value="success">Success Only</option>
            <option value="failed">Failed / Rollback</option>
          </select>
        </div>
        <div class="filter-card__group">
          <AppBadge tone="accent" :icon="ICONS.status.verified">Append-Only Log</AppBadge>
          <button type="button" :disabled="isLoading" class="btn btn--secondary btn--compact" @click="fetchHistory">
            <AppIcon :name="ICONS.sync.retry" size="sm" :class="{ 'animate-spin': isLoading }" />
            Refresh
          </button>
        </div>
      </section>

      <div class="space-y-4">
        <!-- Loading State -->
        <div v-if="isLoading" class="py-16 flex flex-col items-center justify-center text-center space-y-3">
          <span class="material-symbols-outlined text-4xl text-accent animate-spin">progress_activity</span>
          <p class="text-sm font-medium text-ink">Loading repair history...</p>
          <p class="text-xs text-ink-2">Fetching past repair outcomes</p>
        </div>

        <!-- Error State -->
        <ErrorMessage
          v-else-if="errorMessage"
          variant="block"
          title="Failed to load repair history"
          :message="errorMessage"
          retry-label="Retry"
          retry-testid="repair-history-retry"
          @retry="fetchHistory"
        />

        <!-- Empty State -->
        <EmptyState
          v-else-if="filteredRecords.length === 0"
          :kind="hasActiveFilter ? 'filtered' : 'empty'"
          :icon="hasActiveFilter ? undefined : ICONS.status.history"
          :title="hasActiveFilter ? 'No Matching Repairs Found' : 'No Applied Repairs Found'"
          :hint="hasActiveFilter ? 'No repair records match your current search or result filter.' : 'No repairs have been executed yet. Applied repairs will automatically be recorded here.'"
          :action-label="hasActiveFilter ? 'Clear filters' : undefined"
          @action="clearFilters"
        />

        <!-- Records List -->
        <div v-else class="space-y-4">
          <!-- Summary Header -->
          <div class="flex items-center justify-between px-1 gap-2 flex-wrap text-xs">
            <span class="font-semibold text-ink">
              Showing {{ filteredRecords.length }} {{ filteredRecords.length === 1 ? 'repair record' : 'repair records' }}
            </span>
            <span class="text-ink-2 flex items-center gap-1">
              <span class="material-symbols-outlined text-[15px] text-ok" aria-hidden="true">lock</span>
              Read-only history
            </span>
          </div>

          <!-- Cards Stack -->
          <div
            v-for="record in filteredRecords"
            :key="record.id"
            :data-repair-id="record.repair_id"
            class="repair-history-card p-4 rounded-xl bg-surface border border-line space-y-3 transition-colors hover:border-accent/40"
          >
            <!-- Plain-Language Header: Track summary, Timestamp, Status -->
            <div class="flex items-start justify-between gap-3 flex-wrap">
              <div class="space-y-1 min-w-0">
                <p class="text-sm font-semibold text-ink truncate" :title="formatTrackSummary(record)">
                  {{ formatTrackSummary(record) }}
                </p>
                <div class="text-xs text-ink-2 flex items-center gap-1">
                  <span class="material-symbols-outlined text-[14px]" aria-hidden="true">schedule</span>
                  <span>{{ formatDate(record.timestamp) }}</span>
                </div>
              </div>

              <span
                class="px-2 py-1 text-xs font-semibold rounded-md border shrink-0"
                :class="record.result === 'success' ? 'bg-ok/10 text-ok border-ok/20' : 'bg-error/10 text-error border-error/20'"
              >
                {{ record.result === 'success' ? 'Success' : 'Failed / Rolled back' }}
              </span>
            </div>

            <!-- Plain-language rollback note if applicable -->
            <div
              v-if="record.rollback_state"
              class="p-2 rounded-lg bg-warn/10 border border-warn/20 text-xs text-warn flex items-center gap-2"
            >
              <span class="material-symbols-outlined text-[16px] shrink-0" aria-hidden="true">history</span>
              <span>Changes were rolled back automatically to leave your file unchanged.</span>
            </div>

            <!-- Compact Path Change -->
            <div class="px-3 py-2 rounded-lg bg-lowest border border-line/60 font-mono text-xs space-y-1">
              <div class="flex items-start gap-2 text-ink-2">
                <span class="w-20 shrink-0 whitespace-nowrap">Old path:</span>
                <span class="break-all">{{ formatPathDisplay(record.old_path) }}</span>
              </div>
              <div class="flex items-start gap-2" :class="record.result === 'success' ? 'text-ok' : 'text-ink-2'">
                <span class="text-ink-2 w-20 shrink-0 whitespace-nowrap">New path:</span>
                <span class="break-all">{{ formatPathDisplay(record.new_path) }}</span>
              </div>
            </div>

            <!-- Progressive Disclosure: Technical Details -->
            <div>
              <button
                type="button"
                class="inline-flex items-center gap-1 text-xs font-medium text-ink-2 hover:text-ink transition-colors"
                :aria-expanded="isDetailsExpanded(record.id)"
                :aria-controls="`repair-history-details-${record.id}`"
                data-testid="repair-history-details-toggle"
                @click="toggleDetails(record.id)"
              >
                <span
                  class="material-symbols-outlined text-[18px] transition-transform"
                  :class="{ 'rotate-90': isDetailsExpanded(record.id) }"
                  aria-hidden="true"
                >chevron_right</span>
                <span>Technical details</span>
              </button>

              <div
                v-if="isDetailsExpanded(record.id)"
                :id="`repair-history-details-${record.id}`"
                data-testid="repair-history-details"
                class="mt-2 pt-3 border-t border-line/60 space-y-3 text-xs"
              >
                <!-- IDs, Provenance, Baseline -->
                <div class="flex items-center gap-2 flex-wrap font-mono">
                  <span class="px-2 py-1 rounded bg-elevated text-ink">
                    {{ record.repair_id }}
                  </span>
                  <span v-if="record.download_id" class="px-2 py-1 rounded bg-info/10 text-info">
                    Download #{{ record.download_id }}
                  </span>
                  <span v-if="record.old_track_id && record.new_track_id" class="px-2 py-1 rounded bg-accent-tint text-accent">
                    Track #{{ record.old_track_id }} &rarr; #{{ record.new_track_id }}
                  </span>
                  <span class="px-2 py-1 rounded bg-elevated text-ink-2">
                    Provenance: {{ record.provenance }}
                  </span>
                  <span
                    class="inline-flex items-center gap-1 px-2 py-1 rounded font-medium"
                    :class="record.baseline_validation === 'valid' ? 'bg-ok/10 text-ok' : 'bg-warn/10 text-warn'"
                  >
                    Baseline: {{ record.baseline_validation }}
                  </span>
                </div>

                <!-- Cryptographic Hashes Matrix -->
                <div class="grid grid-cols-1 md:grid-cols-2 gap-3 p-3 bg-elevated rounded-lg font-mono">
                  <div class="space-y-1">
                    <span class="block text-label-sm font-semibold uppercase tracking-wider text-ink-2">File SHA-256</span>
                    <div class="space-y-1 text-xs">
                      <p class="break-all"><span class="text-ink-2">Before: </span>{{ record.input_file_hash }}</p>
                      <p class="break-all" :class="record.output_file_hash ? 'text-accent' : 'text-ink-2'">
                        <span class="text-ink-2">After: </span>{{ record.output_file_hash || 'N/A' }}
                      </p>
                    </div>
                  </div>

                  <div class="space-y-1 border-t md:border-t-0 md:border-l border-line pt-2 md:pt-0 md:pl-3">
                    <span class="text-label-sm font-semibold uppercase tracking-wider text-ink-2 flex items-center gap-1">
                      <span>Audio Payload (Frames)</span>
                      <span
                        v-if="record.audio_payload_hash_before && record.audio_payload_hash_after && record.audio_payload_hash_before === record.audio_payload_hash_after"
                        class="text-ok font-sans font-normal flex items-center gap-1"
                      >
                        <span class="material-symbols-outlined text-[13px]" aria-hidden="true">verified</span>
                        Invariant
                      </span>
                    </span>
                    <div class="space-y-1 text-xs">
                      <p class="break-all"><span class="text-ink-2">Before: </span>{{ record.audio_payload_hash_before || 'N/A' }}</p>
                      <p class="break-all"><span class="text-ink-2">After: </span>{{ record.audio_payload_hash_after || 'N/A' }}</p>
                    </div>
                  </div>
                </div>

                <!-- Raw Actions Executed -->
                <div v-if="record.actions && record.actions.length > 0" class="flex items-center gap-2 flex-wrap">
                  <span class="text-label-sm font-semibold uppercase text-ink-2">Actions:</span>
                  <span
                    v-for="(action, aIdx) in record.actions"
                    :key="aIdx"
                    class="px-2 py-1 bg-elevated text-ink text-xs font-mono rounded"
                  >
                    {{ action }}
                  </span>
                </div>

                <!-- Raw Rollback State -->
                <div v-if="record.rollback_state" class="p-2 rounded-lg bg-warn/10 border border-warn/20 font-mono text-warn break-all">
                  Rollback details: {{ record.rollback_state }}
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <template #footer>
      <div class="flex w-full flex-wrap items-center justify-between gap-2">
        <div class="text-xs text-ink-2 flex items-center gap-2">
          <AppIcon :name="ICONS.status.verified" size="sm" class="text-accent shrink-0" />
          <span>Stores a read-only record of past library repairs and rollback outcomes.</span>
        </div>
        <button type="button" class="btn btn--secondary btn--compact" @click="closeModal">Close</button>
      </div>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { parseSqliteUtc } from '@/utils/statusTelemetry';
import { ref, computed, watch } from 'vue';
import BaseModal from '@/components/ui/BaseModal.vue';
import AppIcon from '@/components/ui/AppIcon.vue';
import AppBadge from '@/components/ui/AppBadge.vue';
import EmptyState from '@/components/ui/EmptyState.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import { ICONS } from '@/design/icons';
import { getRepairHistory } from '@/api/metadata';
import type { RepairHistoryRecord } from '@/api/types';

const props = defineProps<{
  modelValue: boolean;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void;
}>();

const records = ref<RepairHistoryRecord[]>([]);
const isLoading = ref(false);
const errorMessage = ref<string | null>(null);
const searchQuery = ref('');
const filterResult = ref<'all' | 'success' | 'failed'>('all');
const expandedDetails = ref<Set<number>>(new Set());

const hasActiveFilter = computed(
  () => Boolean(searchQuery.value.trim()) || filterResult.value !== 'all',
);

function clearFilters() {
  searchQuery.value = '';
  filterResult.value = 'all';
}

function isDetailsExpanded(recordId: number): boolean {
  return expandedDetails.value.has(recordId);
}

function toggleDetails(recordId: number) {
  const next = new Set(expandedDetails.value);
  if (next.has(recordId)) {
    next.delete(recordId);
  } else {
    next.add(recordId);
  }
  expandedDetails.value = next;
}

function closeModal() {
  emit('update:modelValue', false);
}

function formatDate(timestamp: string): string {
  if (!timestamp) return 'N/A';
  try {
    const d = parseSqliteUtc(timestamp) ?? new Date(NaN);
    if (isNaN(d.getTime())) return timestamp;
    return d.toLocaleString();
  } catch {
    return timestamp;
  }
}

function formatPathDisplay(path: string): string {
  if (!path) return 'N/A';
  // Remove absolute home directories for UI privacy while keeping relative music paths
  const normalized = path.replace(/\\/g, '/');
  const syncifyIdx = normalized.indexOf('Syncify/');
  if (syncifyIdx !== -1) {
    return normalized.substring(syncifyIdx);
  }
  const parts = normalized.split('/');
  if (parts.length > 3) {
    return '.../' + parts.slice(-3).join('/');
  }
  return normalized;
}

function formatTrackSummary(record: RepairHistoryRecord): string {
  const preferredPath = record.new_path || record.old_path || '';
  const normalized = preferredPath.replace(/\\/g, '/');
  const filename = normalized.split('/').pop() || '';
  const withoutExt = filename.replace(/\.[^.]+$/, '').trim();
  if (withoutExt) return withoutExt;
  return 'Library track repair';
}

async function fetchHistory() {
  isLoading.value = true;
  errorMessage.value = null;
  try {
    const res = await getRepairHistory(200, 0);
    records.value = res || [];
    expandedDetails.value = new Set();
  } catch (err: any) {
    errorMessage.value =
      typeof err === 'string' ? err : err?.message || 'Failed to fetch repair history';
  } finally {
    isLoading.value = false;
  }
}

const filteredRecords = computed(() => {
  let list = records.value;
  if (filterResult.value !== 'all') {
    list = list.filter((r) => r.result === filterResult.value);
  }
  if (searchQuery.value.trim()) {
    const q = searchQuery.value.toLowerCase().trim();
    list = list.filter(
      (r) =>
        r.repair_id.toLowerCase().includes(q) ||
        r.old_path.toLowerCase().includes(q) ||
        r.new_path.toLowerCase().includes(q) ||
        r.provenance.toLowerCase().includes(q) ||
        (r.download_id && r.download_id.toString().includes(q)) ||
        (r.input_file_hash && r.input_file_hash.toLowerCase().includes(q)),
    );
  }
  return list;
});

watch(
  () => props.modelValue,
  (isOpen) => {
    if (isOpen) {
      fetchHistory();
    }
  },
  { immediate: true },
);
</script>

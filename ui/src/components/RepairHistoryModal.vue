<template>
  <BaseModal
    :open="modelValue"
    title="Applied Repairs History"
    subtitle="Read-only cryptographic log of all executed repairs, hash verifications, and rollback events."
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
              placeholder="Search by path, ID, or provenance..."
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
          <AppBadge tone="accent" :icon="ICONS.status.verified">Audit Trail (Append-Only)</AppBadge>
          <button type="button" :disabled="isLoading" class="btn btn--secondary btn--compact" @click="fetchHistory">
            <AppIcon :name="ICONS.sync.retry" size="sm" :class="{ 'animate-spin': isLoading }" />
            Refresh
          </button>
        </div>
      </section>
      <div class="space-y-6">

        <!-- Loading State -->
        <div v-if="isLoading" class="py-16 flex flex-col items-center justify-center text-center space-y-3">
          <span class="material-symbols-outlined text-4xl text-accent animate-spin">progress_activity</span>
          <p class="text-sm font-medium text-ink">Loading repair history...</p>
          <p class="text-xs text-text-secondary">Retrieving audit records and cryptographic hashes</p>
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
          :kind="searchQuery ? 'filtered' : 'empty'"
          :icon="searchQuery ? undefined : ICONS.status.history"
          title="No Applied Repairs Found"
          :hint="searchQuery ? 'No repair records match your filter criteria.' : 'No repairs have been executed yet. Applied repairs will automatically be logged here with full hash audit trails.'"
        />

        <!-- Records List -->
        <div v-else class="space-y-4">
          <!-- Summary Header -->
          <div class="flex items-center justify-between p-3.5 bg-gray-50 dark:bg-surface-highlight/30 rounded-xl border border-line text-xs">
            <span class="font-bold text-ink">
              Showing {{ filteredRecords.length }} {{ filteredRecords.length === 1 ? 'audit record' : 'audit records' }}
            </span>
            <span class="text-text-secondary flex items-center gap-1">
              <span class="material-symbols-outlined text-[15px] text-emerald-500">lock</span>
              Append-Only Immutability
            </span>
          </div>

          <!-- Cards Stack -->
          <div
            v-for="record in filteredRecords"
            :key="record.id"
            class="repair-history-card p-5 rounded-xl bg-surface border border-line shadow-xs space-y-4 transition-all hover:border-purple-500/40"
          >
            <!-- Header: Timestamp, Repair ID, Result -->
            <div class="flex items-start justify-between gap-3 flex-wrap">
              <div class="space-y-1">
                <div class="flex items-center gap-2 flex-wrap">
                  <!-- Result Badge -->
                  <span
                    :class="[ 'px-2 py-0.5 text-xs font-bold rounded-md uppercase tracking-wider', record.result === 'success' ? 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400 border border-emerald-500/20' : 'bg-red-500/10 text-red-600 dark:text-red-400 border border-red-500/20' ]"
                  >
                    {{ record.result }}
                  </span>

                  <!-- Repair ID -->
                  <span class="px-2 py-0.5 text-xs font-mono rounded bg-elevated text-ink">
                    {{ record.repair_id }}
                  </span>

                  <!-- Download ID / Track ID -->
                  <span v-if="record.download_id" class="px-2 py-0.5 text-xs font-mono rounded bg-blue-500/10 text-blue-600 dark:text-blue-400">
                    Download #{{ record.download_id }}
                  </span>
                  <span v-if="record.old_track_id && record.new_track_id" class="px-2 py-0.5 text-xs font-mono rounded bg-purple-500/10 text-purple-600 dark:text-purple-400">
                    Track #{{ record.old_track_id }} &rarr; #{{ record.new_track_id }}
                  </span>
                </div>

                <div class="text-[11px] text-text-secondary flex items-center gap-2">
                  <span class="flex items-center gap-1">
                    <span class="material-symbols-outlined text-[13px]">schedule</span>
                    {{ formatDate(record.timestamp) }}
                  </span>
                  <span>&bull;</span>
                  <span>Provenance: <strong class="text-ink font-mono">{{ record.provenance }}</strong></span>
                </div>
              </div>

              <!-- Baseline Validation -->
              <div class="shrink-0 text-right">
                <span
                  :class="[ 'inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] font-medium font-mono', record.baseline_validation === 'valid' ? 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400' : 'bg-amber-500/10 text-amber-600 dark:text-amber-400' ]"
                >
                  <span class="material-symbols-outlined text-[13px]">{{ record.baseline_validation === 'valid' ? 'check' : 'warning' }}</span>
                  Baseline: {{ record.baseline_validation }}
                </span>
              </div>
            </div>

            <!-- Path Translation (Sanitized) -->
            <div class="p-3 bg-gray-50 dark:bg-surface-highlight/30 rounded-lg text-xs space-y-1.5">
              <div class="flex items-start gap-2">
                <span class="text-[10px] font-bold uppercase text-red-500 shrink-0 w-16">Old Path:</span>
                <span class="font-mono text-ink break-all">{{ formatPathDisplay(record.old_path) }}</span>
              </div>
              <div class="flex items-start gap-2">
                <span class="text-[10px] font-bold uppercase text-emerald-500 shrink-0 w-16">New Path:</span>
                <span class="font-mono text-ink font-medium break-all">{{ formatPathDisplay(record.new_path) }}</span>
              </div>
            </div>

            <!-- Cryptographic Hashes Matrix -->
            <div class="grid grid-cols-1 md:grid-cols-2 gap-3 p-3 bg-gray-50/70 dark:bg-surface-highlight/20 rounded-lg text-xs font-mono">
              <div class="space-y-1">
                <span class="text-[10px] font-bold uppercase tracking-wider text-text-secondary">File SHA-256</span>
                <div class="space-y-0.5 text-[11px]">
                  <p class="truncate"><span class="text-text-secondary">Before:</span> {{ record.input_file_hash }}</p>
                  <p class="truncate" :class="record.output_file_hash ? 'text-purple-600 dark:text-purple-400' : 'text-text-secondary'">
                    <span class="text-text-secondary">After: </span> {{ record.output_file_hash || 'N/A' }}
                  </p>
                </div>
              </div>

              <div class="space-y-1 border-t md:border-t-0 md:border-l border-line pt-2 md:pt-0 md:pl-3">
                <span class="text-[10px] font-bold uppercase tracking-wider text-text-secondary flex items-center gap-1">
                  <span>Audio Payload (Frames)</span>
                  <span
                    v-if="record.audio_payload_hash_before && record.audio_payload_hash_after && record.audio_payload_hash_before === record.audio_payload_hash_after"
                    class="text-emerald-500 text-[10px] font-sans font-normal flex items-center gap-0.5"
                  >
                    <span class="material-symbols-outlined text-[12px]">verified</span> Invariant
                  </span>
                </span>
                <div class="space-y-0.5 text-[11px]">
                  <p class="truncate"><span class="text-text-secondary">Before:</span> {{ record.audio_payload_hash_before || 'N/A' }}</p>
                  <p class="truncate"><span class="text-text-secondary">After: </span> {{ record.audio_payload_hash_after || 'N/A' }}</p>
                </div>
              </div>
            </div>

            <!-- Actions Executed Badges -->
            <div v-if="record.actions && record.actions.length > 0" class="flex items-center gap-1.5 flex-wrap">
              <span class="text-[10px] font-bold uppercase text-text-secondary mr-1">Actions:</span>
              <span
                v-for="(action, aIdx) in record.actions"
                :key="aIdx"
                class="px-2 py-0.5 bg-elevated text-ink text-[10px] font-mono rounded"
              >
                {{ action }}
              </span>
            </div>

            <!-- Rollback State if any -->
            <div v-if="record.rollback_state" class="p-2.5 bg-amber-500/10 border border-amber-500/20 rounded-lg text-xs text-amber-700 dark:text-amber-300 flex items-start gap-2">
              <span class="material-symbols-outlined text-[16px] text-amber-600 dark:text-amber-400 shrink-0">history</span>
              <div>
                <span class="font-bold">Rollback Event:</span>
                <span class="font-mono text-[11px] ml-1">{{ record.rollback_state }}</span>
              </div>
            </div>
          </div>
        </div>

      </div>
    </div>
    <template #footer>
      <div class="flex w-full flex-wrap items-center justify-between gap-2">
        <div class="text-xs text-text-secondary flex items-center gap-1">
          <AppIcon :name="ICONS.status.verified" size="sm" class="text-accent" />
          Syncify Cryptographic Repair Audit v1.0
        </div>
        <button type="button" class="btn btn--secondary btn--compact" @click="closeModal">Close</button>
      </div>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import { ICONS } from '@/design/icons'
import { getRepairHistory } from '@/api/metadata'
import type { RepairHistoryRecord } from '@/api/types'

const props = defineProps<{
  modelValue: boolean
}>()

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
}>()

const records = ref<RepairHistoryRecord[]>([])
const isLoading = ref(false)
const errorMessage = ref<string | null>(null)
const searchQuery = ref('')
const filterResult = ref<'all' | 'success' | 'failed'>('all')

function closeModal() {
  emit('update:modelValue', false)
}

function formatDate(timestamp: string): string {
  if (!timestamp) return 'N/A'
  try {
    const d = new Date(timestamp)
    if (isNaN(d.getTime())) return timestamp
    return d.toLocaleString()
  } catch {
    return timestamp
  }
}

function formatPathDisplay(path: string): string {
  if (!path) return 'N/A'
  // Remove absolute home directories for UI privacy while keeping relative music paths
  const normalized = path.replace(/\\/g, '/')
  const syncifyIdx = normalized.indexOf('Syncify/')
  if (syncifyIdx !== -1) {
    return normalized.substring(syncifyIdx)
  }
  const parts = normalized.split('/')
  if (parts.length > 3) {
    return '.../' + parts.slice(-3).join('/')
  }
  return normalized
}

async function fetchHistory() {
  isLoading.value = true
  errorMessage.value = null
  try {
    const res = await getRepairHistory(200, 0)
    records.value = res || []
  } catch (err: any) {
    errorMessage.value = typeof err === 'string' ? err : (err?.message || 'Failed to fetch repair history')
  } finally {
    isLoading.value = false
  }
}

const filteredRecords = computed(() => {
  let list = records.value
  if (filterResult.value !== 'all') {
    list = list.filter(r => r.result === filterResult.value)
  }
  if (searchQuery.value.trim()) {
    const q = searchQuery.value.toLowerCase().trim()
    list = list.filter(r =>
      r.repair_id.toLowerCase().includes(q) ||
      r.old_path.toLowerCase().includes(q) ||
      r.new_path.toLowerCase().includes(q) ||
      r.provenance.toLowerCase().includes(q) ||
      (r.download_id && r.download_id.toString().includes(q)) ||
      (r.input_file_hash && r.input_file_hash.toLowerCase().includes(q))
    )
  }
  return list
})

watch(() => props.modelValue, (isOpen) => {
  if (isOpen) {
    fetchHistory()
  }
}, { immediate: true })
</script>

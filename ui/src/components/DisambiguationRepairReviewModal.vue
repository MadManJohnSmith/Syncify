<template>
  <BaseModal
    :open="modelValue"
    title="Track Version Disambiguation Repair Review"
    subtitle="Inspect planned renames for ambiguous album tracks. Applying renames audio + LRC sidecars atomically."
    :icon="ICONS.library.tag"
    size="xl"
    :persistent="isExecuting"
    @close="closeModal"
  >
    <div class="space-y-4">
      <div class="notice-banner is-warn">
        <AppIcon :name="ICONS.status.verified" size="md" class="shrink-0" />
        <span>Nothing changes until you confirm. Each rename is verified with SHA-256 and rolled back if any step fails.</span>
      </div>
      <div class="space-y-6">

        <!-- Loading State -->
        <div v-if="isLoading" class="py-16 flex flex-col items-center justify-center text-center space-y-3">
          <span class="material-symbols-outlined text-4xl text-accent animate-spin">progress_activity</span>
          <p class="text-sm font-medium text-ink">Computing disambiguation repair plan...</p>
          <p class="text-xs text-ink-2">Hashing candidate files and correlating duplicate album tracks</p>
          <button
            type="button"
            class="btn btn--secondary btn--compact"
            data-testid="disambiguation-plan-cancel"
            :disabled="isCancelling"
            @click="cancelPlan"
          >
            {{ isCancelling ? 'Cancelling…' : 'Cancel' }}
          </button>
        </div>

        <!-- Cancelled State (#885): sin resultado, ni error ni «nada que reparar» -->
        <div v-else-if="wasCancelled" class="py-12 text-center space-y-2" data-testid="disambiguation-plan-cancelled">
          <p class="text-sm font-medium text-ink">Plan cancelled</p>
          <p class="text-xs text-ink-2">Nothing was changed. Use Re-run plan to compute it again.</p>
        </div>

        <!-- Error State -->
        <ErrorMessage
          v-else-if="errorMessage"
          variant="block"
          title="Failed to compute disambiguation repair plan"
          :message="errorMessage"
        />

        <!-- Empty State -->
        <EmptyState
          v-else-if="!items.length"
          :icon="ICONS.status.success"
          title="No ambiguous tracks detected"
          hint="Every duplicate title in your library already has a unique, version-aware filename."
        />

        <!-- Plan Summary -->
        <div v-else class="space-y-4">
          <div class="grid grid-cols-2 md:grid-cols-4 gap-3">
            <div class="p-3 rounded-xl bg-elevated border border-line/60">
              <span class="font-bold text-ink-2 uppercase tracking-wider text-[10px]">Candidates</span>
              <p class="text-xl font-bold text-ink">{{ plan?.total_candidates ?? 0 }}</p>
            </div>
            <div class="p-3 rounded-xl bg-elevated border border-line/60">
              <span class="font-bold text-ink-2 uppercase tracking-wider text-[10px]">Renamed</span>
              <p class="text-xl font-bold text-ok">{{ plan?.total_renamed ?? 0 }}</p>
            </div>
            <div class="p-3 rounded-xl bg-elevated border border-line/60">
              <span class="font-bold text-ink-2 uppercase tracking-wider text-[10px]">Skipped</span>
              <p class="text-xl font-bold text-warn">{{ plan?.total_skipped ?? 0 }}</p>
            </div>
            <div class="p-3 rounded-xl bg-elevated border border-line/60">
              <span class="font-bold text-ink-2 uppercase tracking-wider text-[10px]">Ready</span>
              <p class="text-xl font-bold text-accent">{{ readyCount }}</p>
            </div>
          </div>

          <!-- Report-level errors -->
          <div v-if="plan && plan.errors.length > 0" class="p-4 rounded-xl bg-error/10 border border-error/30 space-y-2">
            <h4 class="text-xs font-bold text-error">Skipped candidates</h4>
            <p v-for="(err, idx) in plan.errors" :key="idx" class="text-xs text-error font-mono break-all">{{ err }}</p>
          </div>

          <div
            v-for="item in items"
            :key="`${item.track_id}-${item.target_audio_path}`"
            class="p-4 rounded-xl bg-elevated border border-line space-y-3"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0 space-y-1">
                <p class="text-sm font-semibold text-ink truncate" :title="item.display_title">
                  {{ item.display_title || '(untitled)' }}
                </p>
                <p class="text-[11px] text-ink-2">
                  Track #{{ item.track_id }}
                  <span v-if="item.isrc"> · ISRC {{ item.isrc }}</span>
                  <span v-if="item.file_disambiguator"> · {{ item.file_disambiguator }}</span>
                </p>
              </div>
              <span
                class="px-2.5 py-0.5 text-[10px] font-semibold rounded-full border shrink-0"
                :class="statusBadgeClass(item.status)"
              >
                {{ statusLabel(item.status) }}
              </span>
            </div>

            <!-- Audio rename -->
            <div class="grid md:grid-cols-2 gap-2.5">
              <div class="p-2.5 rounded-lg bg-surface border border-line/60 space-y-1">
                <span class="font-bold text-ink-2 uppercase tracking-wider text-[10px]">Current audio</span>
                <p class="text-xs text-ink font-mono break-all">{{ item.current_audio_path }}</p>
              </div>
              <div class="p-2.5 rounded-lg bg-accent-tint border border-accent/20 space-y-1">
                <span class="font-bold text-accent uppercase tracking-wider text-[10px]">Target audio</span>
                <p class="text-xs text-ink font-mono break-all">{{ item.target_audio_path }}</p>
              </div>
            </div>

            <!-- LRC sidecar rename -->
            <div class="grid md:grid-cols-2 gap-2.5">
              <div class="p-2.5 rounded-lg bg-elevated border border-line/60 space-y-1">
                <span class="font-bold text-ink-2 uppercase tracking-wider text-[10px]">Current LRC</span>
                <p class="text-xs text-ink font-mono break-all">{{ item.current_lrc_path || '—' }}</p>
              </div>
              <div class="p-2.5 rounded-lg bg-accent-tint border border-accent/20 space-y-1">
                <span class="font-bold text-accent uppercase tracking-wider text-[10px]">Target LRC</span>
                <p class="text-xs text-ink font-mono break-all">{{ item.target_lrc_path || '—' }}</p>
              </div>
            </div>

            <!-- Integrity hashes -->
            <div class="p-2.5 rounded-lg bg-elevated border border-line/60 space-y-1">
              <span class="font-bold text-ink-2 uppercase tracking-wider text-[10px]">SHA-256 before</span>
              <p class="text-xs text-ink font-mono break-all">{{ item.sha256_before || '—' }}</p>
              <p v-if="item.output_hashes?.file_hash_after" class="text-xs text-ink font-mono break-all">
                SHA-256 after: {{ item.output_hashes.file_hash_after }}
              </p>
            </div>

            <div v-if="item.applied_actions.length > 0" class="p-2.5 rounded-lg bg-ok/10 border border-ok/20 space-y-1">
              <span class="font-bold text-ok uppercase tracking-wider text-[10px]">Applied actions</span>
              <p v-for="(action, idx) in item.applied_actions" :key="idx" class="text-xs text-ok font-mono break-all">
                {{ action }}
              </p>
            </div>

            <div v-if="item.rollback_state" class="p-2.5 rounded-lg bg-error/10 border border-error/20 space-y-1">
              <span class="font-bold text-error uppercase tracking-wider text-[10px]">Rollback</span>
              <p class="text-xs text-error font-mono break-all">{{ item.rollback_state }}</p>
            </div>
          </div>
        </div>
      </div>
    </div>
    <template #footer>
      <div class="flex w-full flex-wrap items-center justify-between gap-2">
        <div class="text-xs text-ink-2">
          <span v-if="readyCount > 0">{{ readyCount }} rename{{ readyCount > 1 ? 's' : '' }} ready to apply</span>
          <span v-else-if="items.length > 0">No pending renames for this plan</span>
        </div>

        <div class="flex items-center gap-3">
          <button
            @click="fetchPlan"
            :disabled="isLoading"
            class="btn btn--secondary btn--compact"
            title="Recalculate disambiguation repair plan"
          >
            <span class="material-symbols-outlined text-[16px]" :class="{ 'animate-spin': isLoading }">sync</span>
            Re-run plan
          </button>

          <button
            @click="applyRepair"
            :disabled="isLoading || isExecuting || readyCount === 0"
            class="btn btn--primary btn--compact"
            title="Apply the planned renames with SHA-256 verification and rollback protection"
          >
            <span class="material-symbols-outlined text-[16px]" :class="{ 'animate-spin': isExecuting }">
              {{ isExecuting ? 'progress_activity' : 'build_circle' }}
            </span>
            {{ isExecuting ? 'Applying repairs...' : 'Apply repair' }}
          </button>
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
import { computed, ref, watch } from 'vue';
// R13: unified confirm (previously the native plugin-dialog, outside the window).
import { confirm } from '@/composables/useToast';
import { cancelDisambiguationPlan, executeDisambiguationRepair, planDisambiguationRepair } from '@/api/metadata';
import { useToast } from '@/composables/useToast';
import type { DisambiguationRepairReport } from '@/api/types';

const props = defineProps<{
  modelValue: boolean;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void;
}>();

const toast = useToast();

const plan = ref<DisambiguationRepairReport | null>(null);
const isLoading = ref(false);
const isExecuting = ref(false);
const errorMessage = ref<string | null>(null);

const items = computed(() => plan.value?.items ?? []);

// Statuses reported by the backend service:
// plan -> "ready" | "already_disambiguated"; execute -> "repaired_success" |
// "file_not_found" | "repair_input_changed"
const readyCount = computed(() => items.value.filter((item) => item.status === 'ready').length);

function closeModal() {
  // Cerrar mientras se calcula el plan lo para: nadie va a mirar el resultado.
  if (isLoading.value) {
    void cancelPlan();
    return;
  }
  emit('update:modelValue', false);
}

function statusLabel(status: string): string {
  switch (status) {
    case 'ready':
      return 'Ready';
    case 'already_disambiguated':
      return 'Already Disambiguated';
    case 'repaired_success':
      return 'Repaired';
    case 'repair_input_changed':
      return 'Input Changed';
    case 'file_not_found':
      return 'File Not Found';
    default:
      return status;
  }
}

function statusBadgeClass(status: string): string {
  switch (status) {
    case 'repaired_success':
      return 'bg-ok/10 text-ok border-ok/20';
    case 'already_disambiguated':
      return 'bg-highest text-ink-2 border-line';
    case 'repair_input_changed':
      return 'bg-warn/10 text-warn border-warn/20';
    case 'file_not_found':
      return 'bg-error/10 text-error border-error/20';
    default:
      return 'bg-info/10 text-info border-info/20';
  }
}

const isCancelling = ref(false);
const wasCancelled = ref(false);
/** Solo la respuesta del último plan pedido toca el estado del modal. */
let planRequest = 0;

async function fetchPlan() {
  const request = ++planRequest;
  wasCancelled.value = false;
  isLoading.value = true;
  isCancelling.value = false;
  errorMessage.value = null;
  try {
    const result = await planDisambiguationRepair();
    if (request !== planRequest) return;
    plan.value = result;
  } catch (err) {
    if (request !== planRequest) return;
    plan.value = null;
    const message = err instanceof Error ? err.message : String(err);
    // #885: una cancelación pedida por el usuario no es un error que mostrar.
    errorMessage.value = message.startsWith('Cancelled') ? null : message;
  } finally {
    if (request === planRequest) {
      isLoading.value = false;
      isCancelling.value = false;
    }
  }
}

/**
 * #885: para el cálculo del plan (lee y hashea; no hay nada que deshacer) y
 * cierra el modal: un plan cancelado no tiene resultado que enseñar.
 */
async function cancelPlan() {
  if (!isLoading.value || isCancelling.value) return;
  isCancelling.value = true;
  // La respuesta del plan cancelado ya no se muestra.
  planRequest += 1;
  plan.value = null;
  wasCancelled.value = true;
  isLoading.value = false;
  try {
    await cancelDisambiguationPlan();
  } catch (err) {
    console.warn('[DisambiguationRepair] could not cancel the plan:', err);
  } finally {
    isCancelling.value = false;
  }
  emit('update:modelValue', false);
}

async function applyRepair() {
  const currentPlan = plan.value;
  if (!currentPlan || currentPlan.items.length === 0) {
    toast.error('Nothing to apply', 'Re-run the plan to refresh candidates');
    return;
  }

  const confirmed = await confirm(
    `Rename ${readyCount.value} track${readyCount.value > 1 ? 's' : ''} and update the library database? Files changed outside this plan are rolled back automatically.`,
    { title: 'Apply Disambiguation Repair', variant: 'warning' }
  );
  if (confirmed !== true) return;

  isExecuting.value = true;
  try {
    const report = await executeDisambiguationRepair(currentPlan, true);
    plan.value = report;
    if (report.errors.length > 0) {
      toast.warning(
        `Repaired ${report.total_renamed} of ${report.total_candidates} tracks`,
        `${report.total_skipped} skipped · ${report.errors[0]}`
      );
    } else {
      toast.success(
        `Repaired ${report.total_renamed} of ${report.total_candidates} tracks`,
        `${report.total_skipped} skipped`
      );
    }
    await fetchPlan();
  } catch (err) {
    toast.error('Disambiguation repair failed', typeof err === 'string' ? err : String(err));
  } finally {
    isExecuting.value = false;
  }
}

watch(
  () => props.modelValue,
  (newVal) => {
    if (newVal) {
      plan.value = null;
      fetchPlan();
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

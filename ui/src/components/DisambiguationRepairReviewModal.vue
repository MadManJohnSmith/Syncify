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
          <p
            v-if="planProgress.total > 0"
            class="text-xs text-ink-2 tabular-nums"
            data-testid="disambiguation-plan-progress"
          >
            {{ planProgress.current.toLocaleString() }} / {{ planProgress.total.toLocaleString() }} tracks checked
          </p>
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
          <!-- Execution progress banner (#885) -->
          <div
            v-if="isExecuting"
            class="p-3 rounded-xl bg-accent-tint border border-accent/30 flex items-center justify-between gap-3"
            data-testid="disambiguation-execute-progress"
          >
            <div class="flex items-center gap-2 text-xs text-ink tabular-nums">
              <span class="material-symbols-outlined text-[16px] text-accent animate-spin">progress_activity</span>
              <span>
                {{
                  isCancellingExecution
                    ? 'Stopping after the current track…'
                    : executeProgress.total > 0
                    ? `Applying repairs: ${executeProgress.current.toLocaleString()} / ${executeProgress.total.toLocaleString()} tracks`
                    : 'Applying repairs…'
                }}
              </span>
            </div>
          </div>

          <!-- Execution cancelled notice (#885) -->
          <div
            v-else-if="plan?.cancelled"
            class="p-3 rounded-xl bg-warn/10 border border-warn/30 text-xs text-warn"
            data-testid="disambiguation-execute-cancelled"
          >
            Execution stopped early. Already repaired tracks were preserved; remaining tracks were left untouched. Use Re-run plan to refresh candidates.
          </div>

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
            <SectionHeading class="text-xs font-bold text-error">Skipped candidates</SectionHeading>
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
            :disabled="isLoading || isExecuting"
            class="btn btn--secondary btn--compact"
            data-testid="disambiguation-rerun-plan"
            title="Recalculate disambiguation repair plan"
          >
            <span class="material-symbols-outlined text-[16px]" :class="{ 'animate-spin': isLoading }">sync</span>
            Re-run plan
          </button>

          <button
            v-if="isExecuting"
            type="button"
            class="btn btn--secondary btn--compact"
            data-testid="disambiguation-execute-cancel"
            :disabled="isCancellingExecution"
            @click="cancelExecution"
          >
            {{ isCancellingExecution ? 'Stopping…' : 'Cancel' }}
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
            {{
              isExecuting
                ? executeProgress.total > 0
                  ? `Applying ${executeProgress.current}/${executeProgress.total}…`
                  : 'Applying repairs...'
                : 'Apply repair'
            }}
          </button>
        </div>

      </div>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
import BaseModal from '@/components/ui/BaseModal.vue';
import SectionHeading from '@/components/ui/SectionHeading.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import EmptyState from '@/components/ui/EmptyState.vue';
import AppIcon from '@/components/ui/AppIcon.vue';
import { ICONS } from '@/design/icons';
import { computed, onUnmounted, ref, watch } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
// R13: unified confirm (previously the native plugin-dialog, outside the window).
import { confirm } from '@/composables/useToast';
import {
  cancelDisambiguationPlan,
  cancelDisambiguationRepair,
  executeDisambiguationRepair,
  planDisambiguationRepair,
} from '@/api/metadata';
import { TauriEvents } from '@/api/tauri';
import { useGlobalTasks } from '@/composables/useGlobalTasks';
import { useToast } from '@/composables/useToast';
import type { DisambiguationRepairReport } from '@/api/types';

interface DisambiguationRepairProgressPayload {
  phase: 'plan' | 'execute';
  current: number;
  total: number;
  cancelled: boolean;
}

const PLAN_TASK_ID = 'disambiguation-repair-plan';
const EXECUTE_TASK_ID = 'disambiguation-repair-execute';

const props = defineProps<{
  modelValue: boolean;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void;
}>();

const toast = useToast();
const globalTasks = useGlobalTasks();

const plan = ref<DisambiguationRepairReport | null>(null);
const isLoading = ref(false);
const isExecuting = ref(false);
const errorMessage = ref<string | null>(null);
const planProgress = ref({ current: 0, total: 0 });
const executeProgress = ref({ current: 0, total: 0 });
const isCancellingExecution = ref(false);
const activeUnlisteners = new Set<UnlistenFn>();

onUnmounted(() => {
  for (const unlisten of activeUnlisteners) {
    unlisten();
  }
  activeUnlisteners.clear();
});

const items = computed(() => plan.value?.items ?? []);

// Statuses reported by the backend service:
// plan -> "ready" | "already_disambiguated"; execute -> "repaired_success" |
// "file_not_found" | "repair_input_changed"
const readyCount = computed(() => items.value.filter((item) => item.status === 'ready').length);

function closeModal() {
  if (isExecuting.value) return;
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
  planProgress.value = { current: 0, total: 0 };
  globalTasks.addTask({
    id: PLAN_TASK_ID,
    type: 'metadata',
    name: 'Compute disambiguation repair plan',
    description: 'Starting…',
    status: 'running',
    progress: 0,
    current: 0,
    total: 0,
  });

  let unlisten: UnlistenFn | null = null;
  let ok = false;
  let cancelled = false;
  let errText: string | undefined;

  try {
    unlisten = await listen<DisambiguationRepairProgressPayload>(
      TauriEvents.DISAMBIGUATION_REPAIR_PROGRESS,
      (event) => {
        if (request !== planRequest) return;
        const p = event.payload;
        if (p.phase !== 'plan') return;
        planProgress.value = { current: p.current, total: p.total };
        const pct = p.total > 0 ? Math.round((p.current / p.total) * 100) : 0;
        globalTasks.updateTaskProgress(
          PLAN_TASK_ID,
          pct,
          p.current,
          p.total,
          `${p.current.toLocaleString()} of ${p.total.toLocaleString()} tracks`
        );
      }
    );
    activeUnlisteners.add(unlisten);
    if (request !== planRequest || isCancelling.value) {
      cancelled = true;
      return;
    }

    const result = await planDisambiguationRepair();
    if (request !== planRequest) return;
    plan.value = result;
    ok = true;
  } catch (err) {
    if (request !== planRequest) return;
    plan.value = null;
    const message = formatActionError(err);
    // #885: una cancelación pedida por el usuario no es un error que mostrar.
    if (message.startsWith('Cancelled')) {
      cancelled = true;
      errorMessage.value = null;
    } else {
      errText = message;
      errorMessage.value = message;
    }
  } finally {
    if (unlisten) {
      activeUnlisteners.delete(unlisten);
      unlisten();
    }
    if (request === planRequest) {
      isLoading.value = false;
      isCancelling.value = false;
      globalTasks.completeTask(
        PLAN_TASK_ID,
        ok && !cancelled,
        cancelled ? 'Cancelled by the user' : ok ? undefined : errText ?? 'Failed to compute plan'
      );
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
  globalTasks.completeTask(PLAN_TASK_ID, false, 'Cancelled by the user');
  try {
    await cancelDisambiguationPlan();
  } catch (err) {
    console.warn('[DisambiguationRepair] could not cancel the plan:', err);
  } finally {
    isCancelling.value = false;
  }
  emit('update:modelValue', false);
}

/**
 * #885: stops execution before the next track while keeping already-committed
 * tracks intact and visible in the report.
 */
async function cancelExecution() {
  if (!isExecuting.value || isCancellingExecution.value) return;
  isCancellingExecution.value = true;
  try {
    await cancelDisambiguationRepair();
    toast.info('Stopping after the current track…', 'Already repaired tracks will be preserved');
  } catch (err) {
    isCancellingExecution.value = false;
    toast.error('Could not cancel repair', formatActionError(err));
  }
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
  isCancellingExecution.value = false;
  executeProgress.value = { current: 0, total: currentPlan.items.length };
  globalTasks.addTask({
    id: EXECUTE_TASK_ID,
    type: 'metadata',
    name: 'Apply disambiguation repair',
    description: 'Starting…',
    status: 'running',
    progress: 0,
    current: 0,
    total: currentPlan.items.length,
  });

  let unlisten: UnlistenFn | null = null;
  let ok = false;
  let cancelled = false;
  let errText: string | undefined;

  try {
    unlisten = await listen<DisambiguationRepairProgressPayload>(
      TauriEvents.DISAMBIGUATION_REPAIR_PROGRESS,
      (event) => {
        const p = event.payload;
        if (p.phase !== 'execute') return;
        executeProgress.value = { current: p.current, total: p.total };
        const pct = p.total > 0 ? Math.round((p.current / p.total) * 100) : 0;
        globalTasks.updateTaskProgress(
          EXECUTE_TASK_ID,
          pct,
          p.current,
          p.total,
          `${p.current.toLocaleString()} of ${p.total.toLocaleString()} tracks`
        );
      }
    );
    activeUnlisteners.add(unlisten);
    if (isCancellingExecution.value) {
      cancelled = true;
      return;
    }

    const report = await executeDisambiguationRepair(currentPlan, true);
    plan.value = report;
    ok = true;
    cancelled = report.cancelled === true;

    if (report.cancelled) {
      toast.info(
        `Repair stopped: ${report.total_renamed} of ${report.total_candidates} tracks repaired`,
        `${report.total_skipped} skipped before cancel`
      );
    } else if (report.errors.length > 0) {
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
  } catch (err) {
    errText = formatActionError(err);
    toast.error('Disambiguation repair failed', errText);
  } finally {
    if (unlisten) {
      activeUnlisteners.delete(unlisten);
      unlisten();
    }
    isExecuting.value = false;
    isCancellingExecution.value = false;
    globalTasks.completeTask(
      EXECUTE_TASK_ID,
      ok && !cancelled,
      cancelled ? 'Cancelled by the user' : ok ? undefined : errText ?? 'Disambiguation repair failed'
    );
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

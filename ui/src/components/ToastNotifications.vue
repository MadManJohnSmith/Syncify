<template>
  <!-- Toasts: flat cards bottom-right, above the status bar, at most 3 on
       screen (States & Modals). Errors stay until closed and offer
       "Copy full message"; text is selectable and long text expands. Hover or
       keyboard focus pauses the timer; a click on the body never closes. -->
  <section
    class="toast-system pointer-events-none"
    aria-label="Notifications"
    aria-live="polite"
  >
    <TransitionGroup name="toast">
      <div
        v-for="toast in visibleToasts"
        :key="toast.id"
        :class="['toast pointer-events-auto', `toast-${toast.type}`]"
        :role="toast.type === 'error' ? 'alert' : 'status'"
        @mouseenter="pauseToast(toast.id)"
        @mouseleave="resumeToast(toast.id)"
        @focusin="pauseToast(toast.id)"
        @focusout="onFocusOut(toast.id, $event)"
      >
        <div class="toast-body">
          <AppIcon
            :name="iconFor(toast.type)"
            size="md"
            class="toast-icon"
            :class="{ 'animate-spin': toast.type === 'progress' }"
          />

          <div class="toast-message">
            <p class="toast-title select-text">{{ toast.title }}</p>
            <p
              v-if="toast.description"
              class="toast-description select-text"
              :class="{ 'is-clamped': isLong(toast) && !expanded.has(toast.id) }"
            >{{ toast.description }}</p>

            <!-- Aggregated counter (NT-02): one popup stands for many events. -->
            <p v-if="toast.batchCount && toast.batchCount > 1" class="toast-meta">
              {{ toast.batchCount }} events merged · history keeps each one
            </p>

            <div v-if="toast.type === 'progress' && toast.progress !== undefined" class="toast-progress">
              <ProgressBar
                :value="toast.progress"
                :label="toast.title"
              />
              <div class="toast-progress-labels">
                <span>{{ toast.progress }}%</span>
                <span v-if="toast.timeRemaining">{{ toast.timeRemaining }}</span>
              </div>
            </div>
          </div>

          <IconButton
            class="toast-close"
            label="Dismiss notification"
            icon="close"
            icon-size="sm"
            @click="dismissToast(toast.id)"
          />
        </div>

        <div v-if="hasFooter(toast)" class="toast-actions">
          <button
            v-if="isLong(toast)"
            type="button"
            class="toast-link"
            :aria-expanded="expanded.has(toast.id)"
            @click="toggleExpanded(toast.id)"
          >
            {{ expanded.has(toast.id) ? 'Show less' : 'Show details' }}
          </button>
          <button
            v-if="toast.type === 'error'"
            type="button"
            class="toast-link"
            @click="copyToast(toast)"
          >
            <AppIcon :name="copiedId === toast.id ? 'check' : 'content_copy'" size="xs" />
            {{ copiedId === toast.id ? 'Copied' : 'Copy full message' }}
          </button>
          <span class="toast-actions-spacer"></span>
          <button
            v-for="action in toast.actions"
            :key="action.label"
            type="button"
            :class="action.primary ? 'toast-button is-primary' : 'toast-button'"
            @click="handleAction(toast, action)"
          >
            {{ action.label }}
          </button>
        </div>

        <!-- Auto-dismiss countdown -->
        <div
          v-if="toast.autoDismiss && toast.duration && toast.type !== 'progress'"
          class="toast-timer"
        >
          <div
            class="toast-timer-fill"
            :style="{
              width: getTimerProgress(toast) + '%',
              transitionDuration: toast.paused ? '0ms' : '100ms'
            }"
          ></div>
        </div>
      </div>
    </TransitionGroup>
  </section>

  <!-- Internal dialogs: they replace the native alert/confirm/message.
       One look for every confirm in the app: the shared ConfirmDialog. -->
  <ConfirmDialog
    :open="!!activeDialog"
    :title="activeDialog?.title ?? ''"
    :title-id="dialogTitleId"
    :message="activeDialog?.message || undefined"
    :tone="dialogTone"
    :icon="activeDialog?.icon"
    :confirm-label="activeDialog?.confirmLabel"
    :cancel-label="activeDialog?.cancelLabel"
    :hide-cancel="activeDialog?.kind === 'alert'"
    layer="dialog"
    @confirm="acceptDialog"
    @cancel="cancelDialog"
  >
    <div
      v-if="activeDialog?.details"
      class="dialog-details"
      data-testid="confirm-dialog-details"
    >
      <p class="dialog-details-title">{{ activeDialog.details.title }}</p>
      <ul class="dialog-details-list">
        <li v-for="item in activeDialog.details.items" :key="item.label">
          {{ item.label }}: <span class="dialog-details-value">{{ item.value }}</span>
        </li>
      </ul>
    </div>
    <input
      v-if="activeDialog?.kind === 'prompt'"
      ref="dialogInput"
      v-model="dialogValue"
      type="text"
      data-autofocus
      :aria-labelledby="dialogTitleId"
      :placeholder="activeDialog.placeholder"
      class="dialog-input"
      @keydown.enter.prevent="acceptDialog"
    >
  </ConfirmDialog>
</template>

<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { useToast, useDialog, MAX_VISIBLE_TOASTS, type Toast } from '@/composables/useToast'
import { useCopy, fullMessage } from '@/composables/useCopy'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import { TOAST_POLICY } from '@/design/system'
import type { IconName } from '@/design/icons'
import AppIcon from '@/components/ui/AppIcon.vue'
import IconButton from '@/components/IconButton.vue'
import ConfirmDialog from '@/components/ui/ConfirmDialog.vue'
import ProgressBar from '@/components/ui/ProgressBar.vue'
import { nextFormId } from '@/utils/formId'

const dialogTitleId = nextFormId('confirm-dialog-title')

const { toasts, dismiss, pauseToast, resumeToast } = useToast()
const { activeDialog, dialogValue, resolveDialog } = useDialog()
const { announcePolite, announceAssertive, announceProgress, clearProgressKey } = useLiveAnnouncer()

const visibleToasts = computed(() => toasts.value.slice(0, MAX_VISIBLE_TOASTS))

interface AnnouncedToastSnapshot {
  type: Toast['type']
  title: string
  description?: string
  progress?: number
  batchCount?: number
}

const announcedToasts = new Map<string, AnnouncedToastSnapshot>()

function formatToastAnnouncement(toast: Pick<Toast, 'title' | 'description'>): string {
  return toast.description ? `${toast.title}. ${toast.description}` : toast.title
}

watch(
  toasts,
  (list) => {
    const activeIds = new Set<string>()
    for (const toast of list) {
      activeIds.add(toast.id)
      const prev = announcedToasts.get(toast.id)
      const message = formatToastAnnouncement(toast)

      if (!prev) {
        if (toast.type === 'error') {
          announceAssertive(message)
        } else if (toast.type === 'progress') {
          if (toast.progress !== undefined) {
            announceProgress(`toast:${toast.id}`, toast.progress, `${message} (${Math.round(toast.progress)}%)`, { force: true })
          } else {
            announcePolite(message)
          }
        } else {
          announcePolite(message)
        }
      } else if (toast.type === 'progress' && toast.progress !== undefined && toast.progress !== prev.progress) {
        announceProgress(`toast:${toast.id}`, toast.progress, `${message} (${Math.round(toast.progress)}%)`)
      } else if (
        toast.type !== prev.type ||
        toast.title !== prev.title ||
        toast.description !== prev.description ||
        toast.batchCount !== prev.batchCount
      ) {
        if (toast.type === 'error') {
          announceAssertive(message)
        } else {
          announcePolite(message)
        }
      }

      announcedToasts.set(toast.id, {
        type: toast.type,
        title: toast.title,
        description: toast.description,
        progress: toast.progress,
        batchCount: toast.batchCount,
      })
    }

    for (const id of Array.from(announcedToasts.keys())) {
      if (!activeIds.has(id)) {
        announcedToasts.delete(id)
        clearProgressKey(`toast:${id}`)
      }
    }
  },
  { immediate: true, deep: true },
)

onUnmounted(() => {
  for (const id of announcedToasts.keys()) {
    clearProgressKey(`toast:${id}`)
  }
  announcedToasts.clear()
})

/** Text past this length (or with line breaks) starts clamped to 3 lines. */
const LONG_TEXT = TOAST_POLICY.longTextThreshold
/** What the card helpers read; the store hands out readonly toasts. */
type ToastView = Pick<Toast, 'id' | 'type' | 'title' | 'description'> & { actions?: readonly unknown[] }
const expanded = ref(new Set<string>())
const copiedId = ref<string | null>(null)
const { copy } = useCopy()

function iconFor(type: Toast['type']): IconName {
  if (type === 'success') return 'check_circle'
  if (type === 'error') return 'error'
  if (type === 'warning') return 'warning'
  if (type === 'progress') return 'sync'
  return 'info'
}

function isLong(toast: ToastView): boolean {
  const text = toast.description ?? ''
  return text.length > LONG_TEXT || text.includes('\n')
}

function hasFooter(toast: ToastView): boolean {
  return isLong(toast) || toast.type === 'error' || (toast.actions?.length ?? 0) > 0
}

function toggleExpanded(id: string) {
  const next = new Set(expanded.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  expanded.value = next
}

async function copyToast(toast: ToastView) {
  if (await copy(fullMessage(toast.title, toast.description))) {
    copiedId.value = toast.id
    setTimeout(() => { if (copiedId.value === toast.id) copiedId.value = null }, TOAST_POLICY.copiedFeedbackMs)
  }
}

function onFocusOut(id: string, event: FocusEvent) {
  const card = event.currentTarget as HTMLElement | null
  if (card && event.relatedTarget instanceof Node && card.contains(event.relatedTarget)) return
  resumeToast(id)
}

const dialogInput = ref<HTMLInputElement | null>(null)

const dialogTone = computed<'default' | 'danger' | 'warning'>(() => {
    if (activeDialog.value?.variant === 'danger') return 'danger'
    if (activeDialog.value?.variant === 'warning') return 'warning'
    return 'default'
})

watch(activeDialog, (dialog) => {
    if (!dialog) return
    nextTick(() => dialogInput.value?.focus())
})

function acceptDialog() {
    const dialog = activeDialog.value
    if (!dialog) return
    resolveDialog(dialog.kind === 'prompt' ? dialogValue.value : 'confirm')
}

function cancelDialog() {
    resolveDialog(null)
}

function dismissToast(id: string) {
  dismiss(id)
}

function getTimerProgress(toast: { autoDismiss?: boolean; duration?: number; paused?: boolean; timerRemaining?: number; createdAt: number }): number {
  if (!toast.autoDismiss || !toast.duration) return 100
  if (toast.paused && toast.timerRemaining !== undefined) {
    return Math.max(0, (toast.timerRemaining / toast.duration) * 100)
  }
  const elapsed = Date.now() - toast.createdAt
  return Math.max(0, 100 - (elapsed / toast.duration) * 100)
}

function handleAction(toast: { id: string }, action: { handler: () => void }) {
  action.handler()
  dismissToast(toast.id)
}
</script>

<style scoped>
.toast-system {
  position: fixed;
  right: var(--toast-offset-right);
  /* Sits above the status bar. */
  bottom: var(--toast-offset-bottom);
  z-index: var(--z-toast, 100);
  display: flex;
  flex-direction: column-reverse;
  gap: var(--space-2, 8px);
}

.toast {
  width: min(var(--toast-w), calc(100vw - 2 * var(--space-4)));
  border-radius: var(--toast-radius);
  border: 1px solid var(--border);
  background: var(--surface-1);
  color: var(--text-1);
  box-shadow: var(--shadow-pop);
  overflow: hidden;
}

.toast-error { border-color: color-mix(in srgb, var(--error) 45%, var(--border)); }
.toast-warning { border-color: color-mix(in srgb, var(--warn) 45%, var(--border)); }
.toast-progress { border-color: color-mix(in srgb, var(--accent) 45%, var(--border)); }

.toast-body {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2-5, 10px);
  padding: var(--space-2-5, 10px) var(--space-3, 12px);
}

.toast-icon { margin-top: 1px; flex-shrink: 0; }
.toast-success .toast-icon { color: var(--ok); }
.toast-error .toast-icon { color: var(--error); }
.toast-warning .toast-icon { color: var(--warn); }
.toast-info .toast-icon { color: var(--info); }
.toast-progress .toast-icon { color: var(--accent); }

.toast-message { flex: 1; min-width: 0; }
.toast-title { font-size: 13px; font-weight: 600; line-height: 1.35; }
.toast-description {
  margin-top: 2px;
  font-size: 12px;
  line-height: 1.45;
  color: var(--text-2);
  white-space: pre-line;
  overflow-wrap: anywhere;
}
.toast-description.is-clamped {
  display: -webkit-box;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
  overflow: hidden;
}
.toast-meta { margin-top: 2px; font-size: 12px; color: var(--text-2); }

.toast-progress { margin-top: var(--space-2, 8px); }
.toast-progress-track { height: var(--progress-track-h); border-radius: 9999px; background: var(--surface-lowest); overflow: hidden; }
.toast-progress-fill { height: 100%; border-radius: 9999px; background: var(--accent); transition: width var(--motion-progress) var(--motion-ease); }
.toast-progress-labels { display: flex; justify-content: space-between; margin-top: 4px; font-size: 12px; color: var(--text-2); }

.toast-close {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: var(--target-min, 32px);
  height: var(--target-min, 32px);
  margin: -6px -8px -6px 0;
  border-radius: var(--radius-sm, 4px);
  color: var(--text-2);
}
.toast-close:hover { background: var(--surface-2); color: var(--text-1); }

.toast-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-2, 8px);
  padding: 0 var(--space-3, 12px) var(--space-2-5, 10px);
}
.toast-actions-spacer { flex: 1; }
.toast-link {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-height: var(--target-min, 32px);
  font-size: 12px;
  font-weight: 500;
  color: var(--text-2);
}
.toast-link:hover { color: var(--text-1); text-decoration: underline; }
.toast-button {
  min-height: var(--target-min, 32px);
  padding: 0 var(--space-3, 12px);
  border-radius: var(--radius-md, 8px);
  border: 1px solid var(--border);
  background: var(--surface-lowest);
  font-size: 12px;
  font-weight: 500;
  color: var(--text-1);
}
.toast-button:hover { background: var(--surface-2); }
.toast-button.is-primary { background: var(--accent); border-color: var(--accent); color: var(--on-accent); }
.toast-button.is-primary:hover { background: var(--accent-hover); }

.toast-timer { height: 2px; background: var(--surface-2); }
.toast-timer-fill { height: 100%; background: var(--accent); transition-property: width; transition-timing-function: linear; }

.toast-close:focus-visible,
.toast-link:focus-visible,
.toast-button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }

/* Toast Animations */
.toast-enter-active,
.toast-leave-active {
  transition: opacity var(--motion-density) var(--motion-ease), transform var(--motion-density) var(--motion-ease);
}

.toast-enter-from,
.toast-leave-to {
  opacity: 0;
  transform: translateY(8px);
}

.toast-move {
  transition: transform var(--motion-fast) var(--motion-ease);
}

/* Spin Animation */
@keyframes spin {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}

.animate-spin {
  animation: spin 1s linear infinite;
}

/* Structured summary box inside the shared ConfirmDialog */
.dialog-details {
  margin-top: var(--space-3-5, 14px);
  padding: var(--space-3, 12px) var(--space-3-5, 14px);
  border-radius: var(--radius-md);
  border: 1px solid var(--border);
  background: var(--surface-lowest);
}
.dialog-details-title {
  margin-bottom: var(--space-1-5, 6px);
  font-size: 12px;
  font-weight: 600;
  color: var(--text-1);
}
.dialog-details-list {
  margin: 0;
  padding-left: 1rem;
  list-style: disc;
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12px;
  line-height: 1.45;
  color: var(--text-2);
}
.dialog-details-value {
  font-weight: 500;
  color: var(--text-1);
}

/* Prompt field inside the shared ConfirmDialog */
.dialog-input {
  width: 100%;
  height: var(--target-min);
  margin-top: var(--space-3);
  padding: 0 var(--space-2-5);
  border-radius: var(--radius-md);
  border: 1px solid var(--border);
  background: var(--surface-lowest);
  color: var(--text-1);
  font-size: 13px;
}
.dialog-input:focus-visible {
  outline: var(--focus-outline);
  outline-offset: var(--focus-outline-offset);
  border-color: var(--accent);
  box-shadow: var(--focus-ring);
}
</style>

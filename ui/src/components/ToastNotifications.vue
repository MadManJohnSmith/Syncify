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
          <span
            class="toast-icon material-symbols-outlined"
            :class="{ 'animate-spin': toast.type === 'progress' }"
            aria-hidden="true"
          >{{ iconFor(toast.type) }}</span>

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
              <div class="toast-progress-track">
                <div class="toast-progress-fill" :style="{ width: toast.progress + '%' }"></div>
              </div>
              <div class="toast-progress-labels">
                <span>{{ toast.progress }}%</span>
                <span v-if="toast.timeRemaining">{{ toast.timeRemaining }}</span>
              </div>
            </div>
          </div>

          <button
            type="button"
            class="toast-close"
            aria-label="Close notification"
            @click="dismissToast(toast.id)"
          >
            <span class="material-symbols-outlined" aria-hidden="true">close</span>
          </button>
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
            <span class="material-symbols-outlined" aria-hidden="true">{{ copiedId === toast.id ? 'check' : 'content_copy' }}</span>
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

  <!-- Internal dialogs: they replace the native alert/confirm/message -->
  <Teleport to="body">
    <Transition name="dialog-overlay">
      <div
        v-if="activeDialog"
        class="dialog-overlay fixed inset-0 z-[300] flex items-center justify-center p-4"
        @click.self="cancelDialog"
        @keydown.esc="cancelDialog"
      >
        <div
          class="dialog-card w-full max-w-md rounded-2xl shadow-2xl overflow-hidden bg-surface text-ink"
          role="alertdialog"
          aria-modal="true"
          :aria-label="activeDialog.title"
        >
          <div class="flex items-start gap-3 p-5">
            <span
              class="material-symbols-outlined text-2xl shrink-0"
              :class="dialogIconClass"
              aria-hidden="true"
            >{{ dialogIcon }}</span>
            <div class="min-w-0 flex-1">
              <p class="text-base font-semibold">{{ activeDialog.title }}</p>
              <p v-if="activeDialog.message" class="select-text text-sm text-ink-2 mt-1 whitespace-pre-line">
                {{ activeDialog.message }}
              </p>
            </div>
          </div>

          <div v-if="activeDialog.kind === 'prompt'" class="px-5 pb-4">
            <input
              ref="dialogInput"
              v-model="dialogValue"
              type="text"
              :placeholder="activeDialog.placeholder"
              class="w-full px-3 py-2 bg-elevated rounded-lg text-ink focus:outline-none focus:ring-2 focus:ring-accent/50"
              @keydown.enter.prevent="acceptDialog"
            >
          </div>

          <div class="px-5 py-4 border-t border-line flex justify-end gap-3">
            <button
              v-if="activeDialog.kind !== 'alert'"
              class="dialog-cancel px-4 py-2 rounded-lg text-sm font-medium border border-line-strong hover:bg-elevated transition-colors"
              @click="cancelDialog"
            >
              {{ activeDialog.cancelLabel }}
            </button>
            <button
              class="dialog-confirm px-4 py-2 rounded-lg text-sm font-medium transition-colors"
              :class="dialogConfirmClass"
              @click="acceptDialog"
            >
              {{ activeDialog.confirmLabel }}
            </button>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { useToast, useDialog, MAX_VISIBLE_TOASTS, type Toast, type ToastAction } from '@/composables/useToast'
import { useCopy, fullMessage } from '@/composables/useCopy'

const { toasts, dismiss, pauseToast, resumeToast } = useToast()
const { activeDialog, dialogValue, resolveDialog } = useDialog()

const visibleToasts = computed(() => toasts.value.slice(0, MAX_VISIBLE_TOASTS))

/** Text past this length (or with line breaks) starts clamped to 3 lines. */
const LONG_TEXT = 140
/** What the card helpers read; the store hands out readonly toasts. */
type ToastView = Pick<Toast, 'id' | 'type' | 'title' | 'description'> & { actions?: readonly unknown[] }
const expanded = ref(new Set<string>())
const copiedId = ref<string | null>(null)
const { copy } = useCopy()

function iconFor(type: Toast['type']): string {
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
    setTimeout(() => { if (copiedId.value === toast.id) copiedId.value = null }, 1600)
  }
}

function onFocusOut(id: string, event: FocusEvent) {
  const card = event.currentTarget as HTMLElement | null
  if (card && event.relatedTarget instanceof Node && card.contains(event.relatedTarget)) return
  resumeToast(id)
}

const dialogInput = ref<HTMLInputElement | null>(null)

const dialogIcon = computed(() => {
    if (activeDialog.value?.variant === 'danger') return 'error'
    if (activeDialog.value?.variant === 'warning') return 'warning'
    return 'info'
})

const dialogIconClass = computed(() => {
    if (activeDialog.value?.variant === 'danger') return 'text-error'
    if (activeDialog.value?.variant === 'warning') return 'text-warn'
    return 'text-accent'
})

const dialogConfirmClass = computed(() => {
    if (activeDialog.value?.variant === 'danger') return 'bg-error text-white hover:bg-error/80'
    // WF-INK-01: Ink paints --accent almost white (main.css:58) and --on-accent
    // almost black (main.css:61). A fixed text-white over bg-accent left the dialog
    // title and button invisible; the real pair comes from the theme token.
    return 'bg-accent text-on-accent hover:bg-accent-hover'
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
  right: var(--space-4, 16px);
  /* Sits above the 48px status bar. */
  bottom: calc(var(--shell-status-h, 48px) + var(--space-3, 12px));
  z-index: var(--z-toast, 100);
  display: flex;
  flex-direction: column-reverse;
  gap: var(--space-2, 8px);
}

.toast {
  width: min(360px, calc(100vw - 32px));
  border-radius: var(--radius-md, 8px);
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

.toast-icon { font-size: var(--icon-size-md, 18px); margin-top: 1px; flex-shrink: 0; }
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
.toast-progress-track { height: 6px; border-radius: 9999px; background: var(--surface-lowest); overflow: hidden; }
.toast-progress-fill { height: 100%; border-radius: 9999px; background: var(--accent); transition: width 0.3s ease; }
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
.toast-close .material-symbols-outlined { font-size: var(--icon-size-sm, 16px); }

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
.toast-link .material-symbols-outlined { font-size: var(--icon-size-xs, 14px); }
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
  transition: all 0.2s ease;
}

.toast-enter-from,
.toast-leave-to {
  opacity: 0;
  transform: translateY(8px);
}

.toast-move {
  transition: transform 0.15s ease;
}

/* Spin Animation */
@keyframes spin {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}

.animate-spin {
  animation: spin 1s linear infinite;
}

/* Dialogs */
.dialog-overlay {
  background: rgba(0, 0, 0, 0.55);
}

.dialog-overlay-enter-active,
.dialog-overlay-leave-active {
  transition: opacity 0.15s ease;
}

.dialog-overlay-enter-active .dialog-card,
.dialog-overlay-leave-active .dialog-card {
  transition: transform 0.15s ease, opacity 0.15s ease;
}

.dialog-overlay-enter-from,
.dialog-overlay-leave-to {
  opacity: 0;
}

.dialog-overlay-enter-from .dialog-card,
.dialog-overlay-leave-to .dialog-card {
  transform: scale(0.96) translateY(8px);
  opacity: 0;
}
</style>

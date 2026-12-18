<script setup lang="ts">
/**
 * The one modal shell (States & Modals "Modal de formulario").
 *
 * Teleported to body at the modal layer, focus trapped, Esc and backdrop
 * close it unless `persistent` (destructive or unsaved work), and focus goes
 * back to whatever opened it. Sizes follow the 420–640px rule; `xl` is for
 * the side-by-side review modals.
 */
import { computed, ref, toRef, useId } from 'vue'
import AppIcon from './AppIcon.vue'
import { ICONS } from '@/design/icons'
import { useFocusTrap } from '@/composables/useFocusTrap'

const props = withDefaults(
  defineProps<{
    title: string
    subtitle?: string
    size?: 'sm' | 'md' | 'lg' | 'xl'
    /** Esc and the backdrop don't close it; only an explicit button does. */
    persistent?: boolean
    hideClose?: boolean
    role?: 'dialog' | 'alertdialog'
    /** `dialog` stacks above toasts and other modals (the app-wide confirm queue). */
    layer?: 'modal' | 'dialog'
  }>(),
  { size: 'md', persistent: false, hideClose: false, role: 'dialog', layer: 'modal' },
)

const open = defineModel<boolean>('open', { default: false })
const emit = defineEmits<{ close: [] }>()

const card = ref<HTMLElement | null>(null)
useFocusTrap(card, toRef(() => open.value))

const titleId = useId()
const subtitleId = useId()
const describedBy = computed(() => (props.subtitle ? subtitleId : undefined))

function close() {
  open.value = false
  emit('close')
}

function onBackdrop() {
  if (!props.persistent) close()
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && !props.persistent) {
    event.stopPropagation()
    close()
  }
}
</script>

<template>
  <Teleport to="body">
    <Transition name="modal">
      <div v-if="open" class="modal-backdrop" :class="{ 'is-dialog-layer': layer === 'dialog' }" @click.self="onBackdrop" @keydown="onKeydown">
        <div
          ref="card"
          class="modal-card"
          :class="`is-${size}`"
          :role="role"
          aria-modal="true"
          :aria-labelledby="titleId"
          :aria-describedby="describedBy"
          tabindex="-1"
        >
          <header class="modal-header">
            <slot name="icon" />
            <div class="modal-heading">
              <h2 :id="titleId" class="modal-title">{{ title }}</h2>
              <p v-if="subtitle" :id="subtitleId" class="modal-subtitle">{{ subtitle }}</p>
            </div>
            <button v-if="!hideClose" type="button" class="modal-close" aria-label="Close modal" @click="close">
              <AppIcon :name="ICONS.nav.close" size="sm" />
            </button>
          </header>
          <div class="modal-body">
            <slot />
          </div>
          <footer v-if="$slots.footer" class="modal-footer">
            <slot name="footer" :close="close" />
          </footer>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  inset: 0;
  z-index: var(--z-modal, 60);
}
.modal-backdrop.is-dialog-layer {
  z-index: var(--z-dialog, 300);
  display: flex;
  align-items: center;
  justify-content: center;
  padding: var(--space-4);
  background: rgba(0, 0, 0, 0.55);
}
.modal-card {
  display: flex;
  flex-direction: column;
  width: 100%;
  max-height: calc(100vh - 2 * var(--space-8));
  border-radius: var(--radius-lg);
  border: 1px solid var(--border);
  background: var(--surface-1);
  color: var(--text-1);
  box-shadow: var(--shadow-pop);
  outline: none;
}
.modal-card.is-sm { max-width: 420px; }
.modal-card.is-md { max-width: 520px; }
.modal-card.is-lg { max-width: 640px; }
.modal-card.is-xl { max-width: 896px; }
.modal-header { display: flex; align-items: flex-start; gap: var(--space-3); padding: var(--space-4) var(--space-4) 0; }
.modal-heading { flex: 1; min-width: 0; }
.modal-title { font-size: 14px; font-weight: 600; line-height: 1.35; }
.modal-subtitle { margin-top: 2px; font-size: 12px; line-height: 1.45; color: var(--text-2); }
.modal-close {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: var(--target-min);
  height: var(--target-min);
  margin: calc(-1 * var(--space-1)) calc(-1 * var(--space-2)) 0 0;
  border-radius: var(--radius-md);
  color: var(--text-2);
}
.modal-close:hover { background: var(--surface-2); color: var(--text-1); }
.modal-close:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
.modal-body { flex: 1; min-height: 0; overflow: auto; padding: var(--space-4); font-size: 12px; line-height: 1.5; }
.modal-footer {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--space-2);
  padding: 0 var(--space-4) var(--space-4);
}
.modal-enter-active,
.modal-leave-active { transition: opacity 0.15s ease; }
.modal-enter-active .modal-card,
.modal-leave-active .modal-card { transition: transform 0.15s ease; }
.modal-enter-from,
.modal-leave-to { opacity: 0; }
.modal-enter-from .modal-card,
.modal-leave-to .modal-card { transform: scale(0.97) translateY(8px); }
@media (prefers-reduced-motion: reduce) {
  .modal-enter-active, .modal-leave-active,
  .modal-enter-active .modal-card, .modal-leave-active .modal-card { transition: none; }
}
</style>

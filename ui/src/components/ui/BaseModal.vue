<script lang="ts">
let openModalCount = 0
</script>

<script setup lang="ts">
/**
 * The one modal shell (States & Modals "Modal de formulario").
 *
 * Teleported to body at the modal layer, focus trapped, Esc and backdrop
 * close it unless `persistent` (destructive or unsaved work), and focus goes
 * back to whatever opened it. Sizes follow the 420–640px rule; `xl` is for
 * the side-by-side review modals.
 */
import { computed, onBeforeUnmount, ref, toRef, useId, watch } from 'vue'
import AppIcon from './AppIcon.vue'
import { ICONS, type IconName } from '@/design/icons'
import { useFocusTrap } from '@/composables/useFocusTrap'

// Attributes such as data-testid land on the backdrop, the element the old
// hand-made modals carried them on.
defineOptions({ inheritAttrs: false })

const props = withDefaults(
  defineProps<{
    title: string
    subtitle?: string
    /** Icon tile beside the title (accent); a tile in the `icon` slot replaces it. */
    icon?: IconName
    size?: 'sm' | 'md' | 'lg' | 'xl'
    /** Esc and the backdrop don't close it; only an explicit button does. */
    persistent?: boolean
    hideClose?: boolean
    /** Accessible name of the × button, when "Close modal" isn't specific enough. */
    closeLabel?: string
    /** data-testid of the × button, for screens whose tests already name it. */
    closeTestid?: string
    /** Extra class on the card itself, for screens whose tests already name it. */
    cardClass?: string
    role?: 'dialog' | 'alertdialog'
    /** `dialog` stacks above toasts and other modals (the app-wide confirm queue). */
    layer?: 'modal' | 'dialog'
  }>(),
  { size: 'md', persistent: false, hideClose: false, closeLabel: 'Close modal', closeTestid: 'modal-close', role: 'dialog', layer: 'modal' },
)

const open = defineModel<boolean>('open', { default: false })
const emit = defineEmits<{ close: [] }>()

const card = ref<HTMLElement | null>(null)
useFocusTrap(card, toRef(() => open.value))

// Modals opened from inside another modal stack above it, whatever order the
// components mounted in; the count resets once every modal is closed.
const level = ref(0)
function claimLevel() { level.value = ++openModalCount }
function releaseLevel() {
  if (level.value === 0) return
  level.value = 0
  openModalCount = Math.max(0, openModalCount - 1)
}
watch(open, (on) => (on ? claimLevel() : releaseLevel()), { immediate: true })
onBeforeUnmount(releaseLevel)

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
      <div
        v-if="open"
        class="modal-backdrop"
        :class="{ 'is-dialog-layer': layer === 'dialog' }"
        v-bind="$attrs"
        :style="{ '--modal-level': level }"
        @click.self="onBackdrop" @keydown="onKeydown">
        <div
          ref="card"
          class="modal-card"
          :class="[`is-${size}`, cardClass]"
          :role="role"
          aria-modal="true"
          :aria-labelledby="titleId"
          :aria-describedby="describedBy"
          tabindex="-1"
        >
          <header class="modal-header">
            <slot name="icon">
              <span v-if="icon" class="modal-tile" aria-hidden="true"><AppIcon :name="icon" size="md" /></span>
            </slot>
            <div class="modal-heading">
              <h2 :id="titleId" class="modal-title"><slot name="title">{{ title }}</slot></h2>
              <p v-if="subtitle" :id="subtitleId" class="modal-subtitle">{{ subtitle }}</p>
            </div>
            <button v-if="!hideClose" type="button" class="modal-close" :data-testid="closeTestid" :aria-label="closeLabel" @click="close">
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
  z-index: calc(var(--z-modal, 60) + var(--modal-level, 0));
  display: flex;
  align-items: center;
  justify-content: center;
  padding: var(--space-4);
  background: rgba(0, 0, 0, 0.55);
}
.modal-backdrop.is-dialog-layer { z-index: calc(var(--z-dialog, 300) + var(--modal-level, 0)); }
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
.modal-tile {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  border-radius: var(--radius-md);
  border: 1px solid color-mix(in srgb, var(--accent) 30%, transparent);
  background: var(--accent-tint);
  color: var(--accent-ink);
}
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

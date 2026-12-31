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
import { MODAL_DEFAULTS, type ModalPlacement, type ModalSize } from '@/design/system'
import { useFocusTrap } from '@/composables/useFocusTrap'
import { useEscapeLayer } from '@/composables/useEscapeLayer'
import { provideHeadingLevel } from '@/composables/useHeadingLevel'
import { provideScrollClearance } from '@/composables/useScrollClearance'

// Modal titles render as `<h2>`, so SectionHeading inside modal bodies starts at `<h3>`.
provideHeadingLevel(2)

// Attributes such as data-testid land on the backdrop, the element the old
// hand-made modals carried them on.
defineOptions({ inheritAttrs: false })

const props = withDefaults(
  defineProps<{
    title: string
    subtitle?: string
    /** Icon tile beside the title (accent); a tile in the `icon` slot replaces it. */
    icon?: IconName
    size?: ModalSize
    /** Dialog placement: centered modal, top-anchored search palette, or right drawer. */
    placement?: ModalPlacement
    /** Esc and the backdrop don't close it; only an explicit button does. */
    persistent?: boolean
    /** C-59: the backdrop doesn't close it; Esc and the buttons still do. */
    staticBackdrop?: boolean
    hideClose?: boolean
    /** Omit the default header when the slot renders its own (e.g. search bar). */
    hideHeader?: boolean
    /** Remove default body padding/scroll so the caller manages internal panes. */
    flushBody?: boolean
    /** Accessible name of the × button, when "Close modal" isn't specific enough. */
    closeLabel?: string
    /** data-testid of the × button, for screens whose tests already name it. */
    closeTestid?: string
    /** data-testid of the dialog card itself. */
    cardTestid?: string
    /** Extra class on the card itself, for screens whose tests already name it. */
    cardClass?: string
    /** Optional explicit id for the modal title heading (e.g. for aria-labelledby). */
    titleId?: string
    role?: 'dialog' | 'alertdialog'
    /** `dialog` stacks above toasts and other modals (the app-wide confirm queue). */
    layer?: 'modal' | 'dialog'
    /** Trap Tab / Shift+Tab inside the dialog (default: true). */
    trapTab?: boolean
    /** Optional top scroll clearance (px number or CSS length) applied to `.modal-body` (WCAG 2.2 SC 2.4.11 / C43). */
    scrollClearanceTop?: number | string
  }>(),
  {
    size: MODAL_DEFAULTS.size,
    placement: MODAL_DEFAULTS.placement,
    persistent: MODAL_DEFAULTS.persistent,
    hideClose: MODAL_DEFAULTS.hideClose,
    hideHeader: MODAL_DEFAULTS.hideHeader,
    flushBody: MODAL_DEFAULTS.flushBody,
    closeLabel: MODAL_DEFAULTS.closeLabel,
    closeTestid: MODAL_DEFAULTS.closeTestid,
    role: MODAL_DEFAULTS.role,
    layer: MODAL_DEFAULTS.layer,
    trapTab: true,
  },
)

const open = defineModel<boolean>('open', { default: false })
const emit = defineEmits<{ close: []; dismissAttempt: [] }>()

const card = ref<HTMLElement | null>(null)
useFocusTrap(card, toRef(() => open.value), { trapTab: () => props.trapTab })
const { clearanceStyle: modalBodyScrollStyle } = provideScrollClearance(() => props.scrollClearanceTop)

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

const generatedTitleId = useId()
const titleId = computed(() => props.titleId?.trim() || generatedTitleId)
const subtitleId = useId()
const describedBy = computed(() => (props.subtitle ? subtitleId : undefined))

function close() {
  open.value = false
  emit('close')
}

function onBackdrop() {
  if (props.staticBackdrop) return
  if (props.persistent) {
    emit('dismissAttempt')
    return
  }
  close()
}

useEscapeLayer(() => open.value, () => {
  if (props.persistent) {
    emit('dismissAttempt')
    return
  }
  close()
})
</script>

<template>
  <Teleport to="body">
    <Transition name="modal">
      <div
        v-if="open"
        class="modal-backdrop"
        :class="[`is-placement-${placement}`, { 'is-dialog-layer': layer === 'dialog' }]"
        v-bind="$attrs"
        :style="{ '--modal-level': level }"
        @click.self="onBackdrop">
        <div
          ref="card"
          class="modal-card"
          :class="[`is-${size}`, `is-placement-${placement}`, cardClass]"
          :data-testid="cardTestid"
          :role="role"
          aria-modal="true"
          :aria-labelledby="hideHeader ? undefined : titleId"
          :aria-label="hideHeader ? title : undefined"
          :aria-describedby="hideHeader ? undefined : describedBy"
          tabindex="-1"
        >
          <header v-if="!hideHeader" class="modal-header">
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
          <div class="modal-body" :class="{ 'is-flush': flushBody }" :style="modalBodyScrollStyle">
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
  padding: var(--modal-pad);
  background: var(--modal-backdrop);
}
.modal-backdrop.is-placement-top {
  align-items: flex-start;
  padding-top: var(--modal-top-offset);
}
.modal-backdrop.is-placement-right {
  align-items: stretch;
  justify-content: flex-end;
  padding: 0;
}
.modal-backdrop.is-dialog-layer { z-index: calc(var(--z-dialog, 300) + var(--modal-level, 0)); }
.modal-card {
  display: flex;
  flex-direction: column;
  width: 100%;
  max-height: var(--modal-max-h);
  border-radius: var(--modal-radius);
  border: 1px solid var(--border);
  background: var(--surface-1);
  color: var(--text-1);
  box-shadow: var(--shadow-pop);
  outline: 2px solid transparent;
}
.modal-card.is-sm { max-width: var(--modal-w-sm); }
.modal-card.is-md { max-width: var(--modal-w-md); }
.modal-card.is-lg { max-width: var(--modal-w-lg); }
.modal-card.is-xl { max-width: var(--modal-w-xl); }
.modal-card.is-placement-top { max-height: var(--modal-top-max-h); }
.modal-card.is-placement-right {
  max-width: var(--drawer-w);
  height: 100%;
  max-height: 100vh;
  border-radius: 0;
  border-top: 0;
  border-right: 0;
  border-bottom: 0;
}
.modal-header { display: flex; align-items: flex-start; gap: var(--space-3); padding: var(--modal-pad) var(--modal-pad) 0; }
.modal-heading { flex: 1; min-width: 0; }
.modal-tile {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: var(--modal-tile-size);
  height: var(--modal-tile-size);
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
.modal-body { flex: 1; min-height: 0; min-width: 0; overflow-x: hidden; overflow-y: auto; overflow-wrap: anywhere; padding: var(--modal-pad); scroll-padding-top: var(--scroll-clearance-top, 0px); font-size: 12px; line-height: 1.5; }
/* Pruebas v0.6.6: ningún modal se desplaza en horizontal; el contenido se
   parte en filas dentro del ancho del modal. */
.modal-body > * { min-width: 0; max-width: 100%; }
.modal-body.is-flush { padding: 0; display: flex; flex-direction: column; overflow: hidden; }
.modal-footer {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--space-2);
  padding: 0 var(--modal-pad) var(--modal-pad);
}
.modal-enter-active,
.modal-leave-active { transition: opacity var(--motion-fast) var(--motion-ease); }
.modal-enter-active .modal-card,
.modal-leave-active .modal-card { transition: transform var(--motion-fast) var(--motion-ease); }
.modal-enter-from,
.modal-leave-to { opacity: 0; }
.modal-enter-from .modal-card,
.modal-leave-to .modal-card { transform: scale(0.97) translateY(8px); }
.modal-enter-from .modal-card.is-placement-right,
.modal-leave-to .modal-card.is-placement-right { transform: translateX(24px); }
@media (prefers-reduced-motion: reduce) {
  .modal-enter-active, .modal-leave-active,
  .modal-enter-active .modal-card, .modal-leave-active .modal-card { transition: none; }
}
</style>

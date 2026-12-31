<script setup lang="ts">
/**
 * Positioned popover panel for status bar details, filter presets, and quick
 * menus. Renders on `--z-popover` with Escape-to-close support, focus entry,
 * focus return via `useFocusReturn`, and consistent surface/border/radius/
 * shadow tokens from `styles/tokens.css`.
 */
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import AppIcon from './AppIcon.vue'
import { ICONS } from '@/design/icons'
import { useEscapeLayer } from '@/composables/useEscapeLayer'
import { useFocusReturn } from '@/composables/useFocusReturn'

const FOCUSABLE = [
  'a[href]',
  'button:not([disabled])',
  'input:not([disabled]):not([type="hidden"])',
  'select:not([disabled])',
  'textarea:not([disabled])',
  '[tabindex]:not([tabindex="-1"])',
].join(',')

function firstFocusable(root: HTMLElement): HTMLElement | null {
  const preferred = root.querySelector<HTMLElement>('[data-autofocus]')
  if (preferred && !preferred.hasAttribute('inert') && preferred.getAttribute('aria-hidden') !== 'true') {
    return preferred
  }
  const items = Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE))
    .filter((el) => !el.hasAttribute('inert') && el.getAttribute('aria-hidden') !== 'true')
    .sort((a, b) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1))
  return items[0] ?? null
}

defineOptions({ inheritAttrs: false })

const props = withDefaults(
  defineProps<{
    open: boolean
    title?: string
    ariaLabel?: string
    width?: string
    /** Horizontal nudge in px, for an owner keeping the panel in the window. */
    shift?: number
    align?: 'left' | 'right' | 'center'
    side?: 'top' | 'bottom'
    position?: 'absolute' | 'fixed'
    x?: number
    y?: number
    hideClose?: boolean
    closeLabel?: string
    /** Optional explicit focus return target when activeElement isn't the trigger. */
    returnFocusTo?: HTMLElement | null
  }>(),
  {
    title: undefined,
    ariaLabel: undefined,
    width: 'var(--popover-w)',
    shift: 0,
    align: 'left',
    side: 'top',
    position: 'absolute',
    x: undefined,
    y: undefined,
    hideClose: false,
    closeLabel: 'Close panel',
    returnFocusTo: undefined,
  },
)

const emit = defineEmits<{
  close: []
  'update:open': [value: boolean]
}>()

const panelRef = ref<HTMLElement | null>(null)
const focusReturn = useFocusReturn()

defineExpose({ el: panelRef })

const panelStyle = computed<Record<string, string>>(() => {
  const style: Record<string, string> = {
    width: props.width,
  }
  if (props.position === 'fixed') {
    if (props.x !== undefined) style.left = `${props.x}px`
    if (props.y !== undefined) style.top = `${props.y}px`
  } else {
    style['--popover-shift'] = `${props.shift}px`
  }
  return style
})

const panelClasses = computed(() => {
  if (props.position === 'fixed') {
    return ['is-fixed']
  }
  return [`is-align-${props.align}`, `is-side-${props.side}`]
})

function onOutsidePointerDown(event: PointerEvent) {
  const target = event.target as Node | null
  if (!target || !panelRef.value) return
  if (!panelRef.value.contains(target)) {
    focusReturn.skip()
  }
}

function close() {
  emit('update:open', false)
  emit('close')
  focusReturn.restore()
}

watch(
  () => props.open,
  (isOpen, wasOpen) => {
    if (isOpen && !wasOpen) {
      focusReturn.capture(props.returnFocusTo ?? undefined)
      document.addEventListener('pointerdown', onOutsidePointerDown, true)
      void nextTick(() => {
        if (!props.open || !panelRef.value) return
        const target = firstFocusable(panelRef.value) ?? panelRef.value
        target.focus()
      })
    } else if (!isOpen && wasOpen) {
      document.removeEventListener('pointerdown', onOutsidePointerDown, true)
      if (focusReturn.peek()) {
        const active = document.activeElement
        if (!active || active === document.body || panelRef.value?.contains(active)) {
          focusReturn.restore()
        } else {
          focusReturn.skip()
        }
      }
    }
  },
  { immediate: true },
)

onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', onOutsidePointerDown, true)
  focusReturn.skip()
})

useEscapeLayer(() => props.open, close)
</script>

<template>
  <Transition name="popover-fade">
    <div
      v-if="open"
      ref="panelRef"
      v-bind="$attrs"
      class="popover-panel"
      :class="panelClasses"
      :style="panelStyle"
      role="dialog"
      tabindex="-1"
      :aria-label="ariaLabel || title || closeLabel"
    >
      <header v-if="title || !hideClose" class="popover-header">
        <span v-if="title" class="popover-title">{{ title }}</span>
        <span v-else class="popover-spacer" />
        <button
          v-if="!hideClose"
          type="button"
          class="popover-close icon-btn-target"
          :title="closeLabel"
          :aria-label="closeLabel"
          @click="close"
        >
          <AppIcon :name="ICONS.nav.close" size="sm" />
        </button>
      </header>
      <div class="popover-body">
        <slot />
      </div>
      <footer v-if="$slots.footer" class="popover-footer">
        <slot name="footer" :close="close" />
      </footer>
    </div>
  </Transition>
</template>

<style scoped>
.popover-panel {
  position: absolute;
  z-index: var(--z-popover);
  max-width: calc(100vw - 2 * var(--space-4));
  /* `translate` leaves `transform` to the alignment and the transition. */
  translate: var(--popover-shift, 0px) 0;
  padding: var(--popover-pad);
  border-radius: var(--popover-radius);
  border: 1px solid var(--border);
  background: var(--surface-1);
  color: var(--text-1);
  box-shadow: var(--shadow-pop);
}

.popover-panel.is-fixed {
  position: fixed;
  translate: none;
}

.popover-panel:focus:not(:focus-visible) {
  outline: 2px solid transparent;
}

.popover-panel:focus-visible {
  outline: var(--focus-outline);
  outline-offset: var(--focus-outline-offset);
  box-shadow: var(--focus-ring);
}

.popover-panel.is-side-top {
  bottom: calc(100% + var(--space-2));
}

.popover-panel.is-side-bottom {
  top: calc(100% + var(--space-2));
}

.popover-panel.is-align-left {
  left: 0;
}

.popover-panel.is-align-right {
  right: 0;
}

.popover-panel.is-align-center {
  left: 50%;
  transform: translateX(-50%);
}

.popover-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  margin-bottom: var(--space-3);
}

.popover-title {
  font-size: 13px;
  font-weight: 600;
  line-height: 1.35;
  color: var(--text-1);
}

.popover-spacer {
  flex: 1;
}

.popover-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: var(--target-min);
  height: var(--target-min);
  margin: calc(-1 * var(--space-1)) calc(-1 * var(--space-2)) 0 0;
  border-radius: var(--radius-md);
  color: var(--text-2);
}

.popover-close:hover {
  background: var(--surface-2);
  color: var(--text-1);
}

.popover-close:focus-visible {
  outline: var(--focus-outline);
  outline-offset: var(--focus-outline-offset);
  box-shadow: var(--focus-ring);
}

.popover-body {
  font-size: 12px;
  line-height: 1.5;
  color: var(--text-2);
}

.popover-footer {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--space-2);
  margin-top: var(--space-3);
  padding-top: var(--space-3);
  border-top: 1px solid var(--border);
}

.popover-fade-enter-active,
.popover-fade-leave-active {
  transition: opacity var(--motion-fast) var(--motion-ease),
    transform var(--motion-fast) var(--motion-ease);
}

.popover-fade-enter-from,
.popover-fade-leave-to {
  opacity: 0;
}

.popover-panel.is-side-top.popover-fade-enter-from,
.popover-panel.is-side-top.popover-fade-leave-to {
  transform: translateY(6px);
}

.popover-panel.is-side-bottom.popover-fade-enter-from,
.popover-panel.is-side-bottom.popover-fade-leave-to {
  transform: translateY(-6px);
}

.popover-panel.is-align-center.popover-fade-enter-from,
.popover-panel.is-align-center.popover-fade-leave-to {
  transform: translateX(-50%) translateY(6px);
}

@media (prefers-reduced-motion: reduce) {
  .popover-fade-enter-active,
  .popover-fade-leave-active {
    transition: none;
  }
}
</style>

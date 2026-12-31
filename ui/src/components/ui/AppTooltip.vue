<script setup lang="ts">
/**
 * Shared accessible tooltip primitive (WCAG 2.2 SC 1.4.13 & SC 2.1.1).
 *
 * - Hoverable: no `pointer-events-none`; a CSS hover bridge spans the gap
 *   between trigger and tooltip surface and pointer entry is tracked on both.
 * - Dismissible: registered with `useEscapeLayer` so Escape hides only the
 *   active tooltip without moving focus, pointer hover, or closing a modal.
 * - Persistent: stays visible while hovered or focused until dismissed.
 * - Optional `teleport` mode renders in `<body>` with viewport edge clamping
 *   and scroll/resize repositioning for clipped virtualized containers.
 */
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { nextTooltipId } from '@/components/settings/tooltipId'
import { useEscapeLayer } from '@/composables/useEscapeLayer'

const props = withDefaults(
  defineProps<{
    /** Plain text tooltip content (alternative to the `#content` slot). */
    text?: string
    /** Explicit id for `aria-describedby`. Auto-generated via `nextTooltipId` if omitted. */
    id?: string
    /** Prefix used when auto-generating an id. */
    idPrefix?: string
    /** Preferred placement relative to the trigger. */
    placement?: 'top' | 'bottom'
    /** Render the tooltip surface in `<body>` via `<Teleport>` to escape overflow clipping. */
    teleport?: boolean
    /** Width utility class(es) for the tooltip surface. */
    widthClass?: string
    /** Surface background utility class. */
    surfaceClass?: string
    /** Disable opening the tooltip. */
    disabled?: boolean
  }>(),
  {
    text: '',
    id: undefined,
    idPrefix: 'tooltip',
    placement: 'top',
    teleport: false,
    widthClass: 'w-64',
    surfaceClass: 'bg-surface',
    disabled: false,
  },
)

const VIEWPORT_PADDING = 8
const TELEPORT_GAP = 4

const generatedId = nextTooltipId(props.idPrefix)
const tooltipId = computed(() => props.id?.trim() || generatedId)

const triggerHostRef = ref<HTMLElement | null>(null)
const tooltipRef = ref<HTMLElement | null>(null)

const isOpen = ref(false)
const pointerInTrigger = ref(false)
const pointerInTooltip = ref(false)
const hasFocus = ref(false)

const resolvedPlacement = ref<'top' | 'bottom'>(props.placement)
const teleportStyle = ref<Record<string, string>>({})

function updateTeleportPosition() {
  if (!props.teleport || !isOpen.value || !triggerHostRef.value) return
  const triggerRect = triggerHostRef.value.getBoundingClientRect()
  const tipRect = tooltipRef.value?.getBoundingClientRect()
  const tipWidth = tipRect?.width ?? 0
  const tipHeight = tipRect?.height ?? 0
  const viewportWidth = window.innerWidth || 0
  const viewportHeight = window.innerHeight || 0

  let side: 'top' | 'bottom' = props.placement
  let top: number

  if (side === 'bottom') {
    top = triggerRect.bottom + TELEPORT_GAP
    if (
      viewportHeight > 0 &&
      tipHeight > 0 &&
      top + tipHeight > viewportHeight - VIEWPORT_PADDING &&
      triggerRect.top - TELEPORT_GAP - tipHeight >= VIEWPORT_PADDING
    ) {
      side = 'top'
      top = triggerRect.top - TELEPORT_GAP - tipHeight
    }
  } else {
    top = triggerRect.top - TELEPORT_GAP - tipHeight
    if (
      viewportHeight > 0 &&
      tipHeight > 0 &&
      top < VIEWPORT_PADDING &&
      triggerRect.bottom + TELEPORT_GAP + tipHeight <= viewportHeight - VIEWPORT_PADDING
    ) {
      side = 'bottom'
      top = triggerRect.bottom + TELEPORT_GAP
    }
  }

  if (viewportHeight > 0 && tipHeight > 0) {
    const maxTop = Math.max(VIEWPORT_PADDING, viewportHeight - tipHeight - VIEWPORT_PADDING)
    top = Math.min(Math.max(VIEWPORT_PADDING, top), maxTop)
  }

  let left = triggerRect.left
  if (viewportWidth > 0 && tipWidth > 0) {
    const maxLeft = Math.max(VIEWPORT_PADDING, viewportWidth - tipWidth - VIEWPORT_PADDING)
    left = Math.min(Math.max(VIEWPORT_PADDING, left), maxLeft)
  }

  resolvedPlacement.value = side
  teleportStyle.value = {
    top: `${Math.round(top)}px`,
    left: `${Math.round(left)}px`,
  }
}

function open() {
  if (props.disabled) return
  isOpen.value = true
  if (props.teleport) {
    updateTeleportPosition()
    void nextTick(updateTeleportPosition)
  }
}

function close() {
  isOpen.value = false
}

function toggle() {
  if (isOpen.value) {
    close()
  } else {
    open()
  }
}

function dismissByEscape() {
  isOpen.value = false
}

function setExternalFocus(focused: boolean) {
  hasFocus.value = focused
  if (focused) {
    open()
  } else if (!pointerInTrigger.value && !pointerInTooltip.value) {
    close()
  }
}

function onTriggerMouseEnter() {
  pointerInTrigger.value = true
  open()
}

function onTriggerMouseLeave(event: MouseEvent) {
  pointerInTrigger.value = false
  const nextTarget = event.relatedTarget as Node | null
  if (nextTarget && tooltipRef.value?.contains(nextTarget)) return
  if (!pointerInTooltip.value && !hasFocus.value) {
    close()
  }
}

function onTooltipMouseEnter() {
  pointerInTooltip.value = true
}

function onTooltipMouseLeave(event: MouseEvent) {
  pointerInTooltip.value = false
  const nextTarget = event.relatedTarget as Node | null
  if (nextTarget && triggerHostRef.value?.contains(nextTarget)) return
  if (!pointerInTrigger.value && !hasFocus.value) {
    close()
  }
}

function onTriggerFocusIn() {
  hasFocus.value = true
  open()
}

function onTriggerFocusOut(event: FocusEvent) {
  const nextTarget = event.relatedTarget as Node | null
  if (
    nextTarget &&
    (triggerHostRef.value?.contains(nextTarget) || tooltipRef.value?.contains(nextTarget))
  ) {
    return
  }
  hasFocus.value = false
  if (!pointerInTrigger.value && !pointerInTooltip.value) {
    close()
  }
}

const triggerEvents = {
  mouseenter: onTriggerMouseEnter,
  mouseleave: onTriggerMouseLeave,
  focus: onTriggerFocusIn,
  blur: onTriggerFocusOut,
}

useEscapeLayer(() => isOpen.value, dismissByEscape)

function attachPositionListeners() {
  window.addEventListener('scroll', updateTeleportPosition, { capture: true, passive: true })
  window.addEventListener('resize', updateTeleportPosition, { passive: true })
}

function detachPositionListeners() {
  window.removeEventListener('scroll', updateTeleportPosition, true)
  window.removeEventListener('resize', updateTeleportPosition)
}

watch(
  () => props.teleport && isOpen.value,
  (active) => {
    if (active) {
      attachPositionListeners()
      void nextTick(updateTeleportPosition)
    } else {
      detachPositionListeners()
    }
  },
)

watch(
  () => props.placement,
  (value) => {
    resolvedPlacement.value = value
    if (props.teleport && isOpen.value) {
      void nextTick(updateTeleportPosition)
    }
  },
)

onBeforeUnmount(() => {
  detachPositionListeners()
})

defineExpose({
  open,
  close,
  toggle,
  setExternalFocus,
  isOpen,
  tooltipId,
})
</script>

<template>
  <span
    ref="triggerHostRef"
    class="app-tooltip relative inline-flex items-center min-w-0 max-w-full"
    @mouseenter="onTriggerMouseEnter"
    @mouseleave="onTriggerMouseLeave"
    @focusin="onTriggerFocusIn"
    @focusout="onTriggerFocusOut"
  >
    <slot
      :tooltip-id="tooltipId"
      :is-open="isOpen"
      :open="open"
      :close="close"
      :toggle="toggle"
      :trigger-events="triggerEvents"
    />

    <span
      v-if="!teleport"
      v-show="isOpen"
      ref="tooltipRef"
      :id="tooltipId"
      role="tooltip"
      :class="[
        'app-tooltip__surface app-tooltip__surface--inline',
        `app-tooltip__surface--${placement}`,
        widthClass,
        surfaceClass,
        'p-2 text-xs font-normal normal-case text-left text-ink border border-line rounded-lg shadow-xl',
      ]"
      @mouseenter="onTooltipMouseEnter"
      @mouseleave="onTooltipMouseLeave"
      @click.stop
    >
      <slot name="content">{{ text }}</slot>
    </span>

    <Teleport v-if="teleport" to="body">
      <div
        v-if="isOpen"
        ref="tooltipRef"
        :id="tooltipId"
        role="tooltip"
        :style="teleportStyle"
        :class="[
          'app-tooltip__surface app-tooltip__surface--teleported',
          `app-tooltip__surface--${resolvedPlacement}`,
          widthClass,
          surfaceClass,
          'fixed z-50 p-2 text-xs font-normal normal-case text-left text-ink border border-line rounded-lg shadow-xl',
        ]"
        @mouseenter="onTooltipMouseEnter"
        @mouseleave="onTooltipMouseLeave"
      >
        <slot name="content">{{ text }}</slot>
      </div>
    </Teleport>
  </span>
</template>

<style scoped>
.app-tooltip__surface {
  pointer-events: auto;
  max-width: calc(100vw - 2 * var(--space-4));
}

.app-tooltip__surface--inline {
  position: absolute;
  left: 50%;
  transform: translateX(-50%);
  z-index: var(--z-popover);
}

.app-tooltip__surface--inline.app-tooltip__surface--top {
  bottom: calc(100% + var(--space-2));
}

.app-tooltip__surface--inline.app-tooltip__surface--bottom {
  top: calc(100% + var(--space-2));
}

/* Invisible hover bridge spanning the gap between trigger and tooltip surface. */
.app-tooltip__surface--inline.app-tooltip__surface--top::before {
  content: '';
  position: absolute;
  left: 0;
  right: 0;
  top: 100%;
  height: calc(var(--space-2) + 4px);
}

.app-tooltip__surface--inline.app-tooltip__surface--bottom::before {
  content: '';
  position: absolute;
  left: 0;
  right: 0;
  bottom: 100%;
  height: calc(var(--space-2) + 4px);
}

.app-tooltip__surface--teleported.app-tooltip__surface--bottom::before {
  content: '';
  position: absolute;
  left: 0;
  right: 0;
  bottom: 100%;
  height: 8px;
}

.app-tooltip__surface--teleported.app-tooltip__surface--top::before {
  content: '';
  position: absolute;
  left: 0;
  right: 0;
  top: 100%;
  height: 8px;
}

@media (prefers-reduced-motion: reduce) {
  .app-tooltip__surface {
    transition: none;
  }
}

@media (forced-colors: active) {
  .app-tooltip__surface {
    border: 1px solid CanvasText;
    background-color: Canvas;
    color: CanvasText;
  }
}
</style>

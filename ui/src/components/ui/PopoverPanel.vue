<script setup lang="ts">
/**
 * Positioned popover panel for status bar details, filter presets, and quick
 * menus. Renders on `--z-popover` with Escape-to-close support and consistent
 * surface/border/radius/shadow tokens from `styles/tokens.css`.
 */
import { onBeforeUnmount, watch } from 'vue'
import AppIcon from './AppIcon.vue'
import { ICONS } from '@/design/icons'

const props = withDefaults(
  defineProps<{
    open: boolean
    title?: string
    width?: string
    align?: 'left' | 'right' | 'center'
    side?: 'top' | 'bottom'
    hideClose?: boolean
    closeLabel?: string
  }>(),
  {
    title: undefined,
    width: 'var(--popover-w)',
    align: 'left',
    side: 'top',
    hideClose: false,
    closeLabel: 'Close panel',
  },
)

const emit = defineEmits<{
  close: []
  'update:open': [value: boolean]
}>()

function close() {
  emit('update:open', false)
  emit('close')
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && props.open) {
    event.stopPropagation()
    close()
  }
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) document.addEventListener('keydown', onKeydown)
    else document.removeEventListener('keydown', onKeydown)
  },
  { immediate: true },
)

onBeforeUnmount(() => {
  document.removeEventListener('keydown', onKeydown)
})
</script>

<template>
  <Transition name="popover-fade">
    <div
      v-if="open"
      class="popover-panel"
      :class="[`is-align-${align}`, `is-side-${side}`]"
      :style="{ width }"
      role="dialog"
      :aria-label="title || closeLabel"
    >
      <header v-if="title || !hideClose" class="popover-header">
        <span v-if="title" class="popover-title">{{ title }}</span>
        <span v-else class="popover-spacer" />
        <button
          v-if="!hideClose"
          type="button"
          class="popover-close"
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
  padding: var(--popover-pad);
  border-radius: var(--popover-radius);
  border: 1px solid var(--border);
  background: var(--surface-1);
  color: var(--text-1);
  box-shadow: var(--shadow-pop);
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
  outline: none;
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

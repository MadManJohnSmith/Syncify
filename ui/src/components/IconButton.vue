<template>
  <button
    ref="buttonEl"
    :type="type"
    :aria-label="label"
    :title="resolvedTitle"
    :aria-expanded="ariaExpanded"
    :aria-haspopup="ariaHaspopup"
    :aria-controls="ariaControls"
    :disabled="disabled"
  >
    <AppIcon v-if="icon" :name="icon" :size="iconSize" :class="iconClass" />
    <slot />
  </button>
</template>

<script setup lang="ts">
/**
 * Accessible icon-only button primitive.
 *
 * Requires a non-empty `label` mapped to `aria-label` (WCAG 2.2 SC 4.1.2 /
 * ARIA14) and `title` (overridable via `tooltip`), and renders its glyph
 * through `AppIcon` so decorative ligature text never leaks into the
 * accessible name (WCAG 2.2 SC 1.1.1).
 */
import { computed, ref, watch } from 'vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import type { IconName, IconSize } from '@/design/icons'

type AriaHasPopup = boolean | 'true' | 'false' | 'menu' | 'listbox' | 'tree' | 'grid' | 'dialog'
type IconClassValue = string | Record<string, boolean> | Array<string | Record<string, boolean>>

const props = withDefaults(
  defineProps<{
    label: string
    icon?: IconName
    iconSize?: IconSize
    iconClass?: IconClassValue
    tooltip?: string
    ariaExpanded?: boolean | 'true' | 'false'
    ariaHaspopup?: AriaHasPopup
    ariaControls?: string
    disabled?: boolean
    type?: 'button' | 'submit' | 'reset'
  }>(),
  {
    icon: undefined,
    iconSize: undefined,
    iconClass: undefined,
    tooltip: undefined,
    ariaExpanded: undefined,
    ariaHaspopup: undefined,
    ariaControls: undefined,
    disabled: false,
    type: 'button',
  },
)

const resolvedTitle = computed(() => props.tooltip ?? props.label)

watch(
  () => props.label,
  (value) => {
    if (import.meta.env.DEV && !value.trim()) {
      console.warn('[IconButton] A non-empty `label` prop is required for accessible icon buttons.')
    }
  },
  { immediate: true },
)

const buttonEl = ref<HTMLButtonElement | null>(null)

function focus() {
  buttonEl.value?.focus()
}

defineExpose({
  el: buttonEl,
  focus,
})
</script>

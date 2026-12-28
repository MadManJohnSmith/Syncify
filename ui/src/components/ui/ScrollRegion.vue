<script setup lang="ts">
/**
 * Keyboard-focusable scroll container primitive (WCAG 2.2 SC 2.1.1, 2.4.7, 4.1.2).
 *
 * Ensures overflow containers are reachable via Tab (`tabindex="0"`), expose an
 * accessible name (`aria-label` or `aria-labelledby`), preserve native semantics
 * for polymorphic root tags (`div`, `ul`, `section`), and render an inset
 * `:focus-visible` indicator that is never clipped by `overflow: hidden` parents.
 */
import { computed, ref } from 'vue'

export type ScrollRegionTag = 'div' | 'ul' | 'section'

interface ScrollRegionBaseProps {
  /** Root element tag. Defaults to `div`. */
  as?: ScrollRegionTag
  /** Optional explicit ARIA role (e.g. `tabpanel`). Overrides default `region` on `div`. */
  role?: string
}

export type ScrollRegionProps = ScrollRegionBaseProps &
  (
    | { label: string; labelledBy?: string }
    | { label?: string; labelledBy: string }
  )

const props = defineProps<ScrollRegionProps>()

const tag = computed<ScrollRegionTag>(() => props.as ?? 'div')

const hasAccessibleName = computed(
  () => Boolean(props.label?.trim()) || Boolean(props.labelledBy?.trim()),
)

const resolvedRole = computed<string | undefined>(() => {
  if (props.role) return props.role
  if (tag.value === 'div' && hasAccessibleName.value) return 'region'
  return undefined
})

const elRef = ref<HTMLElement | null>(null)

defineExpose({
  el: elRef,
})
</script>

<template>
  <component
    :is="tag"
    ref="elRef"
    class="scroll-region"
    tabindex="0"
    :role="resolvedRole"
    :aria-label="label"
    :aria-labelledby="labelledBy"
  >
    <slot />
  </component>
</template>

<style scoped>
/* WCAG 2.2 SC 2.4.7 (C40 / C45): inset two-color focus indicator compatible
   with main.css global :focus-visible so overflow: hidden ancestors never clip it. */
.scroll-region:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: -2px;
  box-shadow: inset 0 0 0 4px var(--bg-base);
}
</style>

<script setup lang="ts">
/**
 * Contextual heading primitive that emits native `<h2>`–`<h6>` from
 * `parentLevel + 1` (clamped to `6`) or an explicit `level` override while
 * decoupling visual typography (`size` or caller classes) from outline depth.
 */
import { computed } from 'vue'
import { useHeadingLevel } from '@/composables/useHeadingLevel'

export type SectionHeadingLevel = 2 | 3 | 4 | 5 | 6
export type SectionHeadingSize = 'xl' | 'lg' | 'md' | 'sm' | 'xs' | 'overline'

const SIZE_CLASSES: Record<SectionHeadingSize, string> = {
  xl: 'text-xl font-bold text-ink',
  lg: 'text-lg font-semibold text-ink',
  md: 'text-base font-semibold text-ink',
  sm: 'text-sm font-semibold text-ink',
  xs: 'text-xs font-semibold text-ink',
  overline: 'text-xs font-semibold uppercase tracking-wider text-ink-2',
}

const props = withDefaults(
  defineProps<{
    /** Explicit semantic heading level override (`2`–`6`). */
    level?: SectionHeadingLevel
    /** Additional depth offset applied on top of `parentLevel + 1`. */
    offset?: number
    /** Optional visual typography preset decoupled from semantic level. */
    size?: SectionHeadingSize
  }>(),
  {
    level: undefined,
    offset: 0,
    size: undefined,
  },
)

const { nextLevel } = useHeadingLevel(() => props.level)

const resolvedLevel = computed<SectionHeadingLevel>(() => {
  const raw = props.level !== undefined ? props.level : nextLevel.value + props.offset
  const clamped = Math.min(6, Math.max(2, Math.round(raw)))
  return clamped as SectionHeadingLevel
})

const tag = computed(() => `h${resolvedLevel.value}` as const)
const sizeClass = computed(() => (props.size ? SIZE_CLASSES[props.size] : undefined))
</script>

<template>
  <component :is="tag" :class="sizeClass">
    <slot />
  </component>
</template>

<template>
  <span
    class="material-symbols-outlined"
    :class="{ 'material-symbols-filled': filled }"
    :aria-hidden="decorative ? 'true' : undefined"
  ><slot>{{ name }}</slot></span>
</template>

<script setup lang="ts">
/**
 * Shared Material Symbols icon primitive.
 *
 * Decorative by default (`aria-hidden="true"`) so assistive technologies do not
 * announce raw snake_case font ligatures (WCAG 2.2 SC 1.1.1). Pass
 * `:decorative="false"` along with semantic attributes (`role="img"`,
 * `aria-label`) for rare standalone meaningful icons.
 */
withDefaults(
  defineProps<{
    name?: string
    decorative?: boolean
    filled?: boolean
  }>(),
  {
    name: undefined,
    decorative: true,
    filled: false,
  },
)
</script>

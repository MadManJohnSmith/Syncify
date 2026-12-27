<script setup lang="ts">
/**
 * Shared explicit-content indicator ("E") for track rows, cards and review
 * comparisons (QA WP-9: C-43, L-49, L-85).
 */
withDefaults(
  defineProps<{
    explicit?: boolean | null
  }>(),
  {
    explicit: false,
  },
)
</script>

<template>
  <span
    v-if="explicit"
    class="explicit-badge inline-flex items-center justify-center shrink-0 rounded-sm border border-line bg-elevated px-1 text-label-sm font-semibold leading-none text-ink-2 uppercase select-none"
    title="Explicit"
    aria-label="Explicit"
    role="img"
    data-testid="explicit-badge"
  >E</span>
</template>

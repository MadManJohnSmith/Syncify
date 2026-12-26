<script setup lang="ts">
/**
 * #748: a row's list in one line. The chip shows `summary`; the full breakdown
 * is its accessible name and a tooltip kept outside the virtual list so it
 * isn't clipped.
 */
import { ref } from 'vue'

defineProps<{
  summary: string
  lines: Array<{ id: number; text: string }>
  testid: string
}>()

const anchor = ref<HTMLElement | null>(null)
const position = ref<{ top: string; left: string } | null>(null)

function show() {
  const rect = anchor.value?.getBoundingClientRect()
  if (rect) position.value = { top: `${rect.bottom + 4}px`, left: `${rect.left}px` }
}

function hide() {
  position.value = null
}
</script>

<template>
  <span
    v-if="lines.length"
    ref="anchor"
    tabindex="0"
    class="min-w-0 max-w-full px-2 py-0.5 rounded bg-accent-tint text-accent-ink text-xs font-semibold target-min inline-flex items-center"
    :data-testid="testid"
    :aria-label="lines.map(l => l.text).join(', ')"
    @mouseenter="show"
    @mouseleave="hide"
    @focus="show"
    @blur="hide"
  ><span class="truncate">{{ summary }}</span></span>
  <Teleport to="body">
    <div
      v-if="position"
      role="tooltip"
      class="fixed z-50 max-w-xs p-2 text-xs text-ink bg-elevated border border-line rounded-lg shadow-xl pointer-events-none"
      :style="position"
    >
      <p v-for="line in lines" :key="line.id" class="truncate">{{ line.text }}</p>
    </div>
  </Teleport>
</template>

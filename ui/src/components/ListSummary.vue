<script setup lang="ts">
/**
 * #748: a row's list in one line. The chip shows `summary`; the full breakdown
 * is its accessible name and a tooltip kept outside the virtual list so it
 * isn't clipped.
 */
import { AppTooltip } from '@/components/ui'

defineProps<{
  summary: string
  lines: Array<{ id: number; text: string }>
  testid: string
}>()
</script>

<template>
  <AppTooltip
    v-if="lines.length"
    id-prefix="list-summary-tip"
    placement="bottom"
    teleport
    width-class="max-w-xs"
    surface-class="bg-elevated"
  >
    <template #default="{ tooltipId, isOpen, triggerEvents }">
      <span
        tabindex="0"
        class="min-w-0 max-w-full px-2 py-0.5 rounded bg-accent-tint text-accent-ink text-xs font-semibold target-min inline-flex items-center focus-visible:focus-ring"
        :data-testid="testid"
        :aria-label="lines.map(l => l.text).join(', ')"
        :aria-describedby="isOpen ? tooltipId : undefined"
        v-on="triggerEvents"
      ><span class="truncate">{{ summary }}</span></span>
    </template>
    <template #content>
      <p v-for="line in lines" :key="line.id" class="truncate">{{ line.text }}</p>
    </template>
  </AppTooltip>
</template>

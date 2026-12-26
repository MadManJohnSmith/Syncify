<script setup lang="ts">
/** C-52: the one grid/list switch, in the filter card's chip style. */
import AppIcon from './AppIcon.vue'
import { ICONS } from '@/design/icons'
import type { ViewMode } from '@/composables/useViewMode'

const mode = defineModel<ViewMode>({ required: true })

const options = [
  { value: 'list', label: 'List view', icon: ICONS.library.listView },
  { value: 'grid', label: 'Grid view', icon: ICONS.library.gridView },
] as const
</script>

<template>
  <div class="view-mode" role="group" aria-label="Layout" data-testid="view-mode-toggle">
    <button
      v-for="option in options"
      :key="option.value"
      type="button"
      class="filter-chip target-min"
      :data-testid="`view-mode-${option.value}`"
      :aria-pressed="mode === option.value"
      :aria-label="option.label"
      :title="option.label"
      @click="mode = option.value"
    >
      <AppIcon :name="option.icon" size="sm" />
    </button>
  </div>
</template>

<style scoped>
.view-mode { display: inline-flex; gap: var(--space-1); }
</style>

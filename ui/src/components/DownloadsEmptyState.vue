<template>
  <div class="downloads-empty flex flex-col items-center justify-center text-center py-16 px-6" data-testid="downloads-empty">
    <span :class="['material-symbols-outlined mb-4', variant === 'filtered' ? 'text-[60px]' : 'text-[72px]', iconClass]" aria-hidden="true">{{ icon }}</span>
    <SectionHeading class="text-xl font-bold text-ink mb-2" data-testid="downloads-empty-title">{{ title }}</SectionHeading>
    <p v-if="description" class="text-ink-2 mb-6 max-w-md">{{ description }}</p>
    <div v-if="variant !== 'loading'" class="flex flex-wrap items-center justify-center gap-3">
      <button
        v-if="variant === 'filtered'"
        type="button"
        data-testid="empty-clear-filters"
        :class="secondaryButton"
        @click="$emit('clear-filters')"
      >
        Clear All Filters
      </button>
      <template v-else-if="variant === 'empty'">
        <button type="button" data-testid="empty-download-favorites" :class="primaryButton" @click="$emit('download-favorites')">
          Download Favorites
        </button>
        <button type="button" data-testid="empty-open-library" :class="secondaryButton" @click="$emit('open-library')">
          Browse Library
        </button>
      </template>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { SectionHeading } from '@/components/ui'
import { primaryButton, secondaryButton } from '@/utils/uiClasses'

/**
 * Estado vacío con la forma de los de Biblioteca: icono grande, título,
 * explicación y botones. `loading` no ofrece acciones; `filtered` ofrece
 * limpiar filtros; `empty` ofrece el siguiente paso útil.
 */
const props = defineProps<{
  variant: 'loading' | 'filtered' | 'empty' | 'tab'
  title: string
  description?: string
}>()

defineEmits<{
  (e: 'clear-filters'): void
  (e: 'download-favorites'): void
  (e: 'open-library'): void
}>()

const icon = computed(() => ({
  loading: 'hourglass_empty',
  filtered: 'filter_list_off',
  empty: 'download',
  tab: 'inbox',
})[props.variant])

const iconClass = computed(() =>
  props.variant === 'loading' ? 'text-accent' : 'text-ink-3',
)
</script>

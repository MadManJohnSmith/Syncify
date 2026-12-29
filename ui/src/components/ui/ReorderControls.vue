<template>
  <div
    :title="disabled && disabledReason ? disabledReason : undefined"
    :class="[
      'inline-flex items-center gap-1',
      revealOnHover
        ? 'opacity-0 group-hover:opacity-100 focus-within:opacity-100 [@media(hover:none)]:opacity-100 transition-opacity'
        : '',
    ]"
  >
    <button
      type="button"
      data-reorder-control="prev"
      :disabled="disabled || disablePrev"
      :aria-label="prevLabel"
      :title="disabled && disabledReason ? disabledReason : prevLabel"
      class="icon-btn-target inline-flex h-8 w-8 items-center justify-center rounded text-ink-2 hover:text-accent-ink hover:bg-elevated focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-30 disabled:hover:text-ink-2"
      @click.stop="emit('move-prev')"
    >
      <span class="material-symbols-outlined text-[16px]" aria-hidden="true">{{ prevIcon }}</span>
    </button>
    <button
      type="button"
      data-reorder-control="next"
      :disabled="disabled || disableNext"
      :aria-label="nextLabel"
      :title="disabled && disabledReason ? disabledReason : nextLabel"
      class="icon-btn-target inline-flex h-8 w-8 items-center justify-center rounded text-ink-2 hover:text-accent-ink hover:bg-elevated focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-30 disabled:hover:text-ink-2"
      @click.stop="emit('move-next')"
    >
      <span class="material-symbols-outlined text-[16px]" aria-hidden="true">{{ nextIcon }}</span>
    </button>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'

const props = withDefaults(
  defineProps<{
    itemLabel: string
    orientation?: 'vertical' | 'horizontal'
    disablePrev?: boolean
    disableNext?: boolean
    disabled?: boolean
    disabledReason?: string
    revealOnHover?: boolean
  }>(),
  {
    orientation: 'vertical',
    disablePrev: false,
    disableNext: false,
    disabled: false,
    disabledReason: undefined,
    revealOnHover: true,
  },
)

const emit = defineEmits<{
  (e: 'move-prev'): void
  (e: 'move-next'): void
}>()

const prevIcon = computed(() =>
  props.orientation === 'horizontal' ? 'keyboard_arrow_left' : 'keyboard_arrow_up',
)

const nextIcon = computed(() =>
  props.orientation === 'horizontal' ? 'keyboard_arrow_right' : 'keyboard_arrow_down',
)

const prevLabel = computed(() =>
  props.orientation === 'horizontal'
    ? `Move ${props.itemLabel} left`
    : `Move ${props.itemLabel} up`,
)

const nextLabel = computed(() =>
  props.orientation === 'horizontal'
    ? `Move ${props.itemLabel} right`
    : `Move ${props.itemLabel} down`,
)
</script>

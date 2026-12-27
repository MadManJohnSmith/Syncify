<template>
  <div
    :draggable="true"
    :data-testid="`draggable-item-${index}`"
    :class="[
      'flex items-center gap-4 p-3 rounded-lg border bg-surface transition-colors group',
      isDragging
        ? 'border-accent bg-accent-soft'
        : 'border-line hover:bg-elevated',
      isDropTarget ? 'ring-2 ring-accent' : ''
    ]"
    @dragstart="handleDragStart"
    @dragend="handleDragEnd"
    @dragover.prevent="handleDragOver"
    @dragleave="handleDragLeave"
    @drop.prevent="handleDrop"
  >
    <div
      class="text-ink-3 group-hover:text-ink-2 cursor-grab active:cursor-grabbing"
      :data-testid="`drag-handle-${index}`"
    >
      <span class="material-symbols-outlined">drag_indicator</span>
    </div>
    <div class="h-6 w-6 rounded-full bg-elevated flex items-center justify-center text-xs font-medium text-ink-2">{{ index }}</div>
    <slot name="leading" />
    <span class="flex-1 min-w-0">
      <span class="block text-sm font-medium text-ink">{{ text }}</span>
      <span v-if="subtitle" class="block text-xs text-ink-2 capitalize">{{ subtitle }}</span>
    </span>
    <div class="flex items-center gap-2">
      <slot name="actions" />
      <div class="flex items-center gap-1 opacity-0 group-hover:opacity-100 focus-within:opacity-100 [@media(hover:none)]:opacity-100 transition-opacity">
        <button
          type="button"
          :disabled="index === 1"
          :aria-label="`Move ${text} up`"
          class="icon-btn-target inline-flex h-8 w-8 items-center justify-center rounded text-ink-2 hover:text-accent-ink hover:bg-elevated disabled:opacity-30 disabled:hover:text-ink-2"
          @click.stop="$emit('move-up')"
        >
          <span class="material-symbols-outlined text-[16px]">keyboard_arrow_up</span>
        </button>
        <button
          type="button"
          :disabled="index === total"
          :aria-label="`Move ${text} down`"
          class="icon-btn-target inline-flex h-8 w-8 items-center justify-center rounded text-ink-2 hover:text-accent-ink hover:bg-elevated disabled:opacity-30 disabled:hover:text-ink-2"
          @click.stop="$emit('move-down')"
        >
          <span class="material-symbols-outlined text-[16px]">keyboard_arrow_down</span>
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue'

const props = withDefaults(
  defineProps<{
    text: string
    index: number
    total?: number
    subtitle?: string
  }>(),
  { total: 0 }
)

const emit = defineEmits([
  'move-up',
  'move-down',
  'drag-start',
  'reorder',
])

const isDragging = ref(false)
const isDropTarget = ref(false)

// Callers that do not pass `total` still need the last row to disable "down",
// so fall back to "at least this row" rather than leaving the button live.
const total = computed(() => props.total || props.index)

function handleDragStart(event: DragEvent) {
  isDragging.value = true
  event.dataTransfer?.setData('text/plain', String(props.index))
  if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move'
  emit('drag-start', props.index - 1)
}

function handleDragOver() {
  isDropTarget.value = true
}

// Passing over a child also fires dragleave: only leaving the row counts.
function handleDragLeave(event: DragEvent) {
  const row = event.currentTarget as HTMLElement
  if (!row.contains(event.relatedTarget as Node | null)) isDropTarget.value = false
}

function handleDrop() {
  isDropTarget.value = false
  emit('reorder', props.index - 1)
}

function handleDragEnd() {
  isDragging.value = false
  isDropTarget.value = false
}
</script>
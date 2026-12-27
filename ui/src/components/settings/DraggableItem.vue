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
      <ReorderControls
        :item-label="text"
        :disable-prev="index === 1"
        :disable-next="index === total"
        @move-prev="$emit('move-up')"
        @move-next="$emit('move-down')"
      />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue'
import ReorderControls from '@/components/ui/ReorderControls.vue'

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
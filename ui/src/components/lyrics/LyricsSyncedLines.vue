<template>
  <div class="flex-1 overflow-y-auto custom-scrollbar fluid-panel-pad" data-testid="synced-lyrics-container">
    <div class="space-y-1 max-w-2xl mx-auto">
      <button
        v-for="(line, index) in lines"
        :key="index"
        type="button"
        :data-line-index="index"
        :ref="el => setLineRef(el, index)"
        :dir="textDirection(line.text)"
        :class="[
          'synced-line w-full text-left flex items-start gap-4 py-2 px-4 rounded-lg transition-colors cursor-pointer appearance-none border-0 bg-transparent focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent',
          isActiveLine(index) ? 'bg-accent-soft' : 'hover:bg-elevated'
        ]"
        @click="emit('seekLine', index)"
      >
        <!-- LY-01: Only show timestamps when toggled or in edit mode -->
        <span v-if="showTimestamps" class="timestamp text-xs font-mono text-ink-2 w-16 shrink-0 pt-1">{{ line.label }}</span>
        <p :class="[
          'text-lg transition-colors',
          isActiveLine(index) ? 'text-accent font-medium' : 'text-ink-2'
        ]">{{ line.text || '…' }}</p>
      </button>
      <slot />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, watch, type Ref } from 'vue'
import { textDirection } from '../../utils/lyricsPresentation'

export interface SyncedLyricDisplayLine {
  t: number
  label: string
  text: string
}

const props = defineProps<{
  lines: SyncedLyricDisplayLine[]
  showTimestamps: boolean
  autoScroll: boolean
  positionSource: {
    positionSec: Ref<number>
  }
}>()

const emit = defineEmits<{
  (e: 'seekLine', index: number): void
}>()

const activeLineIndex = computed(() => {
  const lines = props.lines
  if (lines.length === 0) return -1
  const pos = props.positionSource.positionSec.value
  let idx = -1
  for (let i = 0; i < lines.length; i++) {
    if (lines[i].t <= pos + 0.05) idx = i
    else break
  }
  return idx
})

/** PL-67: las líneas del mismo instante que la activa también lo están. */
function isActiveLine(index: number): boolean {
  const active = activeLineIndex.value
  return active >= 0 && props.lines[index]?.t === props.lines[active]?.t
}

const lineRefs = new Map<number, HTMLElement>()
function setLineRef(el: unknown, index: number): void {
  if (el instanceof HTMLElement) lineRefs.set(index, el)
  else lineRefs.delete(index)
}

async function scrollToActiveLine(idx: number, behavior: ScrollBehavior): Promise<void> {
  if (!props.autoScroll || idx < 0) return
  await nextTick()
  const el = lineRefs.get(props.lines.findIndex(line => line.t === props.lines[idx]?.t))
  // jsdom (tests) does not implement scrollIntoView
  if (el && typeof el.scrollIntoView === 'function') {
    el.scrollIntoView({ behavior, block: 'center' })
  }
}

watch(activeLineIndex, (idx) => scrollToActiveLine(idx, 'smooth'))
// En pausa no llega ningún tick: al abrir la letra hay que ir ya a la línea activa.
onMounted(() => scrollToActiveLine(activeLineIndex.value, 'auto'))
</script>

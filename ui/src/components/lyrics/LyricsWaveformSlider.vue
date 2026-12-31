<template>
  <div
    class="waveform-display h-32 bg-shell border-b border-line relative cursor-pointer focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
    role="slider"
    tabindex="0"
    aria-label="Seek audio position"
    aria-valuemin="0"
    :aria-valuemax="Math.max(0, Math.round(durationSec))"
    :aria-valuenow="Math.round(currentPosition)"
    :aria-valuetext="`${formatClock(currentPosition)} of ${formatClock(durationSec)}`"
    title="Click or use arrow keys to seek. The bars are decorative, not the audio waveform."
    @click="seekFromWaveform($event)"
    @keydown="handleWaveformKeydown"
  >
    <div aria-hidden="true" class="absolute inset-x-0 top-0 bottom-6 flex items-end gap-0.5 px-2">
      <div v-for="(h, i) in waveformBars" :key="i" class="flex-1 bg-accent/40 rounded-t pointer-events-none" :style="{ height: h + '%' }"></div>
    </div>
    <!-- Timestamp markers -->
    <div
      v-for="(t, i) in markedTimestamps"
      :key="'m' + i"
      class="waveform-marker absolute bottom-6 w-0.5 h-4 bg-accent pointer-events-none"
      :style="{ left: linePct(t) + '%' }"
    ></div>
    <!-- Playhead -->
    <div class="waveform-playhead absolute top-0 bottom-6 w-0.5 bg-accent pointer-events-none" :style="{ left: linePct(currentPosition) + '%' }"></div>
    <!-- Time ruler -->
    <div class="absolute bottom-0 left-0 right-0 h-6 flex items-center px-4 pointer-events-none">
      <span v-for="t in waveRulerTicks" :key="t" class="flex-1 text-center text-label-sm text-ink-2 tabular-nums">{{ formatClock(t) }}</span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, type Ref } from 'vue'
import { formatClock } from '../../utils/lrcParser'

const props = defineProps<{
  positionSource: {
    positionSec: Ref<number>
  }
  durationSec: number
  waveformBars: number[]
  markedTimestamps: number[]
  waveRulerTicks: number[]
}>()

const emit = defineEmits<{
  (e: 'seekPercent', pct: number): void
}>()

const currentPosition = computed(() => props.positionSource.positionSec.value)

function linePct(sec: number): number {
  const dur = props.durationSec
  if (dur <= 0) return 0
  return Math.min(100, Math.max(0, (sec / dur) * 100))
}

function seekFromWaveform(e: MouseEvent) {
  const target = e.currentTarget as HTMLElement
  const rect = target.getBoundingClientRect()
  const ratio = rect.width > 0 ? (e.clientX - rect.left) / rect.width : 0
  emit('seekPercent', ratio * 100)
}

function handleWaveformKeydown(e: KeyboardEvent) {
  const dur = props.durationSec
  if (dur <= 0) return
  const stepSec = 5
  const largeStepSec = 15
  let nextSec: number | null = null
  if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') {
    nextSec = Math.max(0, currentPosition.value - stepSec)
  } else if (e.key === 'ArrowRight' || e.key === 'ArrowUp') {
    nextSec = Math.min(dur, currentPosition.value + stepSec)
  } else if (e.key === 'PageDown') {
    nextSec = Math.max(0, currentPosition.value - largeStepSec)
  } else if (e.key === 'PageUp') {
    nextSec = Math.min(dur, currentPosition.value + largeStepSec)
  } else if (e.key === 'Home') {
    nextSec = 0
  } else if (e.key === 'End') {
    nextSec = dur
  }
  if (nextSec !== null) {
    e.preventDefault()
    e.stopPropagation()
    emit('seekPercent', (nextSec / dur) * 100)
  }
}
</script>

<style scoped>
@media (forced-colors: active) {
  .waveform-display {
    border: 1px solid ButtonBorder;
  }

  .waveform-display:focus-visible {
    outline: 2px solid Highlight;
    outline-offset: -2px;
  }

  .waveform-marker {
    border-inline-start: 2px solid CanvasText;
  }

  .waveform-playhead {
    border-inline-start: 2px solid Highlight;
  }
}
</style>

<template>
  <div class="shrink-0 px-6 py-4 border-t border-line bg-elevated">
    <div class="flex items-center gap-4">
      <button @click="emit('togglePlayback')" class="p-2 bg-accent hover:bg-accent-hover text-on-accent rounded-full transition-colors" title="Play the downloaded track">
        <span class="material-symbols-outlined text-[20px]">{{ isPlaying ? 'pause' : 'play_arrow' }}</span>
      </button>
      <div class="flex-1">
        <SeekBar
          :value="positionSource.positionSec.value"
          :max="durationSec"
          label="Playback position"
          @seek="emit('seek', $event)"
        />
      </div>
      <span class="text-sm font-mono text-ink-2 w-28 text-right">{{ currentTimeLabel }} / {{ totalTimeLabel }}</span>
      <button
        type="button"
        @click="emit('toggleAutoScroll')"
        :class="[
          'p-2 rounded-lg transition-colors',
          autoScroll ? 'bg-accent-soft text-accent' : 'hover:bg-highest text-ink-2'
        ]"
        title="Auto-scroll"
        aria-label="Auto-scroll"
        :aria-pressed="autoScroll"
      >
        <span class="material-symbols-outlined text-[18px]">sync</span>
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, type Ref } from 'vue'
import SeekBar from '@/components/ui/SeekBar.vue'
import { formatClock as formatPlaybackClock } from '@/utils/clock'

const props = defineProps<{
  positionSource: {
    positionSec: Ref<number>
  }
  durationSec: number
  isPlaying: boolean
  autoScroll: boolean
}>()

const emit = defineEmits<{
  (e: 'togglePlayback'): void
  (e: 'seek', sec: number): void
  (e: 'toggleAutoScroll'): void
}>()

const currentTimeLabel = computed(() =>
  formatPlaybackClock(props.positionSource.positionSec.value, { showHours: false }),
)
const totalTimeLabel = computed(() =>
  formatPlaybackClock(props.durationSec, { showHours: false }),
)
</script>

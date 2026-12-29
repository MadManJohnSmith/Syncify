<template>
  <div class="flex-1">
    <SeekBar
      :value="positionSource.positionSec.value"
      :max="durationSec"
      label="Playback position"
      @seek="emit('seek', $event)"
    />
  </div>
  <span class="text-sm font-mono text-ink-2 w-24 text-right">{{ currentTimeLabel }} / {{ totalTimeLabel }}</span>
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
}>()

const emit = defineEmits<{
  (e: 'seek', sec: number): void
}>()

const currentTimeLabel = computed(() =>
  formatPlaybackClock(props.positionSource.positionSec.value, { showHours: false }),
)
const totalTimeLabel = computed(() =>
  formatPlaybackClock(props.durationSec, { showHours: false }),
)
</script>

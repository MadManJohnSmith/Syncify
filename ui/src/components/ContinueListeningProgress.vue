<template>
  <p class="text-xs text-ink-2 truncate">{{ artist }} · {{ detail }}</p>
  <div v-if="progress !== null" class="mt-1 h-1 rounded-full bg-elevated overflow-hidden">
    <div class="h-full rounded-full bg-accent" :style="{ width: `${progress}%` }"></div>
  </div>
</template>

<script setup lang="ts">
import { computed, type Ref } from 'vue'
import { formatClock } from '@/utils/clock'

const props = defineProps<{
  artist: string
  clockSource: {
    positionSec: Ref<number>
    durationSec: Ref<number>
  }
}>()

const detail = computed(() => {
  const duration = props.clockSource.durationSec.value
  const position = props.clockSource.positionSec.value
  return duration > 0
    ? `${formatClock(duration - position, { rounding: 'round', showHours: false })} left`
    : 'Now playing'
})

const progress = computed(() => {
  const duration = props.clockSource.durationSec.value
  const position = props.clockSource.positionSec.value
  return duration > 0 ? Math.min(100, Math.round((position / duration) * 100)) : null
})
</script>

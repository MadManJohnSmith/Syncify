<template>
  <span
    v-if="variant === 'elapsed'"
    class="text-xs font-mono text-ink-2 tabular-nums w-10"
  >{{ elapsedLabel }}</span>
  <SeekBar
    v-else
    :value="clockSource.positionSec.value"
    :max="clockSource.durationSec.value || 0"
    data-testid="fullscreen-seek"
    @seek="emit('seek', $event)"
  />
</template>

<script setup lang="ts">
import { computed, type Ref } from 'vue'
import { formatClock } from '../../utils/clock'
import { SeekBar } from '../ui'

const props = defineProps<{
  variant: 'elapsed' | 'seekbar'
  clockSource: {
    positionSec: Ref<number>
    durationSec: Ref<number>
  }
}>()

const emit = defineEmits<{ (e: 'seek', sec: number): void }>()

const elapsedLabel = computed(() => formatClock(props.clockSource.positionSec.value))
</script>

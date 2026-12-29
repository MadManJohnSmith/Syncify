<template>
  <span
    class="font-mono text-[10px] text-ink-3 shrink-0 tabular-nums hidden sm:inline lg:hidden"
    data-testid="status-bar-time"
  >
    {{ elapsedLabel }} / {{ totalLabel }}
  </span>
</template>

<script setup lang="ts">
import { computed, type Ref } from 'vue'
import { formatClock } from '@/utils/clock'

const props = defineProps<{
  clockSource: {
    positionSec: Ref<number>
    durationSec: Ref<number>
  }
}>()

const elapsedLabel = computed(() => formatClock(props.clockSource.positionSec.value, { showHours: false }))
const totalLabel = computed(() => formatClock(props.clockSource.durationSec.value, { showHours: false }))
</script>

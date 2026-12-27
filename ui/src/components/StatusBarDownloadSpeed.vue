<template>
  <span class="text-ink">{{ formattedSpeed }}</span>
</template>

<script setup lang="ts">
import { computed, type Ref } from 'vue'
import { formatDownloadSpeed } from '../utils/statusTelemetry'

const props = defineProps<{
  speedSource: { kbps: Ref<number | null> }
}>()

const formattedSpeed = computed(() => formatDownloadSpeed(props.speedSource.kbps.value))
</script>

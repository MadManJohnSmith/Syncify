<script setup lang="ts">
/** The services of a card in one line: the name, or "N services". */
import { computed } from 'vue'
import ListSummary from '@/components/ListSummary.vue'

const props = defineProps<{
  services: Array<{ serviceId: number; serviceName: string }>
}>()

const lines = computed(() => props.services.map(s => ({ id: s.serviceId, text: s.serviceName })))
const summary = computed(() =>
  props.services.length === 1 ? props.services[0]!.serviceName : `${props.services.length} services`
)
</script>

<template>
  <ListSummary :lines="lines" :summary="summary" testid="services-summary" />
</template>

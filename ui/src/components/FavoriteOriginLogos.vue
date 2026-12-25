<script setup lang="ts">
/**
 * L-67: dónde está marcado de verdad un favorito. Con orígenes de la tabla
 * `favorites` pinta el logo de cada servicio; sin ellos (corazón solo local o
 * sin fila de servicio) deja la etiqueta de texto de siempre. Un corazón que
 * ningún servicio aceptó (`local_only`) dice «Local favorite».
 */
import { computed } from 'vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import { formatServiceName } from '@/composables/useGlobalTasks'

const props = defineProps<{
  origins?: string[] | null
  service?: string | null
  /** El corazón se guardó solo en Syncify porque ningún servicio lo aceptó. */
  localOnly?: boolean
}>()

const names = computed(() => (props.origins ?? []).filter(Boolean))
const title = computed(() => `Favorite on ${names.value.map(formatServiceName).join(', ')}`)
</script>

<template>
  <span
    v-if="names.length > 0"
    class="inline-flex items-center gap-1 shrink-0"
    :title="title"
    :aria-label="title"
    data-testid="favorite-origins"
  >
    <ServiceLogo v-for="name in names" :key="name" :service="name" size="sm" />
  </span>
  <AppBadge
    v-else-if="localOnly"
    tone="neutral"
    title="Saved only in Syncify: no connected service accepted this favorite"
    data-local-favorite="true"
  >Local favorite</AppBadge>
  <AppBadge v-else tone="neutral">{{ service || 'local' }}</AppBadge>
</template>

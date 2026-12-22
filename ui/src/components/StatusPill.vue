<template>
  <component
    :is="interactive ? 'button' : 'div'"
    :type="interactive ? 'button' : undefined"
    :aria-pressed="interactive ? active : undefined"
    :class="plain
      ? ['status-pill status-pill--plain inline-flex items-center gap-1 text-ink-2', interactive ? 'cursor-pointer hover:text-ink hover:underline' : '', active ? 'text-accent-ink' : '']
      : [
        'status-pill flex items-center gap-2 min-h-8 px-3 py-1 rounded-lg border text-xs font-semibold shadow-xs bg-surface text-ink-2',
        active ? 'border-accent/40 bg-accent-soft' : 'border-line',
        interactive ? 'cursor-pointer hover:bg-elevated' : '',
      ]"
    :title="title"
  >
    <span v-if="!plain" :class="['material-symbols-outlined text-[15px]', iconClass]" aria-hidden="true">{{ icon }}</span>
    <span>{{ label }}:</span>
    <strong class="font-bold text-ink tabular-nums">{{ value.toLocaleString() }}</strong>
  </component>
</template>

<script setup lang="ts">
import { inject } from 'vue'
import { PLAIN_COUNTS_KEY } from './ui/plainCounts'

// Dentro de la cabecera de página, texto y no píldora (#19, pruebas v0.6.6).
const plain = inject(PLAIN_COUNTS_KEY, false)
/**
 * La píldora de contador de la cabecera de Biblioteca («Active: 3»), como
 * componente para que Descargas use exactamente el mismo aspecto.
 */
withDefaults(defineProps<{
  icon: string
  iconClass?: string
  label: string
  value: number
  title?: string
  /** Se pinta como botón (filtro) en lugar de como dato. */
  interactive?: boolean
  active?: boolean
}>(), {
  iconClass: 'text-accent',
  title: undefined,
  interactive: false,
  active: false,
})
</script>

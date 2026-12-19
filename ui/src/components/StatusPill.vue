<template>
  <component
    :is="interactive ? 'button' : 'div'"
    :type="interactive ? 'button' : undefined"
    :aria-pressed="interactive ? active : undefined"
    :class="[
      'status-pill flex items-center gap-2 min-h-8 px-3 py-1 rounded-lg border text-xs font-semibold shadow-xs bg-surface text-ink-2',
      active ? 'border-accent/40 bg-accent-soft' : 'border-line',
      interactive ? 'cursor-pointer hover:bg-elevated' : '',
    ]"
    :title="title"
  >
    <span :class="['material-symbols-outlined text-[15px]', iconClass]" aria-hidden="true">{{ icon }}</span>
    <span>{{ label }}:</span>
    <strong class="font-bold text-ink tabular-nums">{{ value.toLocaleString() }}</strong>
  </component>
</template>

<script setup lang="ts">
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

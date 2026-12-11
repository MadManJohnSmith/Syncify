<template>
  <component
    :is="interactive ? 'button' : 'div'"
    :type="interactive ? 'button' : undefined"
    :aria-pressed="interactive ? active : undefined"
    :class="[
      'status-pill flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-xs font-semibold shadow-xs bg-white dark:bg-surface-dark text-gray-700 dark:text-gray-300',
      active ? 'border-primary/40 bg-primary/15' : 'border-gray-200 dark:border-border-dark',
      interactive ? 'cursor-pointer hover:bg-gray-50 dark:hover:bg-surface-highlight' : '',
    ]"
    :title="title"
  >
    <span :class="['material-symbols-outlined text-[15px]', iconClass]" aria-hidden="true">{{ icon }}</span>
    <span>{{ label }}:</span>
    <strong class="font-bold text-gray-900 dark:text-white tabular-nums">{{ value.toLocaleString() }}</strong>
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
  iconClass: 'text-primary',
  title: undefined,
  interactive: false,
  active: false,
})
</script>

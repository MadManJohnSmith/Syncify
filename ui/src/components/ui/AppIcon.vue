<script setup lang="ts">
/**
 * Icono del sistema de diseño: un símbolo del registro (`design/icons.ts`),
 * un paso de la escala de 5 tamaños y el estado activo (relleno, peso 400).
 * Decorativo por defecto; con `label` se anuncia como imagen.
 */
import { computed } from 'vue'
import { ICON_SIZES, type IconName, type IconSize } from '@/design/icons'

const props = withDefaults(
  defineProps<{ name: IconName; size?: IconSize; active?: boolean; label?: string }>(),
  { size: 'sm', active: false, label: undefined },
)

const style = computed(() => ({
  fontSize: ICON_SIZES[props.size],
  fontVariationSettings: props.active
    ? "'FILL' 1, 'wght' var(--icon-weight-active), 'GRAD' 0, 'opsz' 20"
    : "'FILL' 0, 'wght' var(--icon-weight-default), 'GRAD' 0, 'opsz' 20",
}))
</script>

<template>
  <span
    class="material-symbols-outlined app-icon"
    :style="style"
    :role="label ? 'img' : undefined"
    :aria-label="label"
    :aria-hidden="label ? undefined : 'true'"
  >{{ name }}</span>
</template>

<style scoped>
.app-icon {
  width: 1em;
  height: 1em;
  line-height: 1;
  overflow: hidden;
  flex-shrink: 0;
  user-select: none;
}
</style>

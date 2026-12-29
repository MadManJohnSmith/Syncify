<template>
  <span ref="root" class="relative inline-flex items-stretch">
    <button
      type="button"
      :data-testid="testid"
      :disabled="disabled"
      :title="title"
      :class="[buttonClass, 'rounded-r-none']"
      @click="emit('primary')"
    >
      <slot />
    </button>
    <button
      ref="triggerRef"
      type="button"
      :data-testid="testid ? `${testid}-menu` : undefined"
      :disabled="disabled"
      v-bind="triggerAttrs"
      :aria-label="menuLabel"
      :title="menuLabel"
      :class="[buttonClass, 'rounded-l-none px-1 ml-px']"
      @click="toggle"
      @keydown="onTriggerKeydown"
    >
      <AppIcon :name="ICONS.nav.expand" size="sm" />
    </button>
    <div
      v-if="open"
      ref="menuRef"
      v-bind="menuAttrs"
      :class="[
        'absolute right-0 z-40 w-60 rounded-xl border border-line bg-elevated p-2 text-left font-normal whitespace-normal shadow-xl',
        placement === 'up' ? 'bottom-full mb-1' : 'top-full mt-1',
      ]"
      @keydown="onMenuKeydown"
    >
      <button
        v-for="option in options"
        :key="option.id"
        type="button"
        role="menuitem"
        :data-testid="option.testid ?? (testid ? `${testid}-option-${option.id}` : undefined)"
        :disabled="option.disabled"
        class="w-full rounded-lg px-2 py-2 text-left target-min hover:bg-surface disabled:opacity-40 disabled:cursor-not-allowed"
        @click="choose(option.id)"
      >
        <span class="block text-xs font-semibold text-ink">{{ option.label }}</span>
        <span v-if="option.description" class="block text-[11px] text-ink-2">{{ option.description }}</span>
      </button>
    </div>
  </span>
</template>

<script setup lang="ts">
/**
 * Botón partido genérico (mismo aspecto que el de descarga con calidad,
 * #767): la mitad izquierda hace la acción principal y la flecha abre un menú
 * de alternativas. Pruebas v0.6.6: Accounts lo usa para «Sync now» con
 * «Sync all accounts» en el menú.
 */
import { ref } from 'vue'
import AppIcon from './AppIcon.vue'
import { ICONS } from '@/design/icons'
import { useMenuButton } from '@/composables/useMenuButton'

export interface SplitActionOption {
  id: string
  label: string
  description?: string
  disabled?: boolean
  testid?: string
}

withDefaults(
  defineProps<{
    options: SplitActionOption[]
    testid?: string
    title?: string
    menuLabel?: string
    disabled?: boolean
    buttonClass?: string
    placement?: 'down' | 'up'
  }>(),
  { testid: undefined, title: undefined, menuLabel: 'More options', buttonClass: '', placement: 'down' },
)

const emit = defineEmits<{
  (e: 'primary'): void
  (e: 'choose', id: string): void
}>()

const root = ref<HTMLElement | null>(null)

const {
  isOpen: open,
  triggerRef,
  menuRef,
  triggerAttrs,
  menuAttrs,
  close,
  toggle,
  onTriggerKeydown,
  onMenuKeydown,
} = useMenuButton({
  rootRef: root,
})

function choose(id: string) {
  close({ restoreFocus: true })
  emit('choose', id)
}
</script>

<template>
  <span ref="root" class="relative inline-flex items-stretch">
    <button
      type="button"
      :data-testid="testid"
      :disabled="disabled"
      :title="title"
      :aria-busy="busy || undefined"
      :class="[buttonClass, 'rounded-r-none']"
      @click="onPrimary"
    >
      <slot />
    </button>
    <button
      ref="triggerRef"
      type="button"
      :data-testid="triggerTestid ?? (testid ? `${testid}-menu` : undefined)"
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
      :data-testid="menuTestid"
      :class="[
        'absolute right-0 z-40 rounded-xl border border-line bg-elevated p-2 text-left font-normal whitespace-normal shadow-xl',
        menuClass,
        opensUp ? 'bottom-full mb-1' : 'top-full mt-1',
      ]"
      @keydown="onMenuKeydown"
    >
      <slot name="menu-header" />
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
      <slot name="menu-footer" />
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

const props = withDefaults(
  defineProps<{
    options: SplitActionOption[]
    testid?: string
    title?: string
    menuLabel?: string
    disabled?: boolean
    busy?: boolean
    buttonClass?: string
    /** `auto`: hacia arriba salvo que arriba no quepa (L-84). */
    placement?: 'down' | 'up' | 'auto'
    menuClass?: string
    menuTestid?: string
    triggerTestid?: string
  }>(),
  {
    testid: undefined,
    title: undefined,
    menuLabel: 'More options',
    buttonClass: '',
    placement: 'down',
    menuClass: 'w-60',
    menuTestid: undefined,
    triggerTestid: undefined,
  },
)

const emit = defineEmits<{
  (e: 'primary'): void
  (e: 'choose', id: string): void
  (e: 'open'): void
}>()

const root = ref<HTMLElement | null>(null)
const opensUp = ref(props.placement === 'up')
/** Alto aproximado del menú: con menos sitio encima, se abre hacia abajo. */
const MENU_HEIGHT = 360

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
  onOpen: () => {
    opensUp.value = props.placement === 'up'
      || (props.placement === 'auto' && (root.value?.getBoundingClientRect().top ?? 0) > MENU_HEIGHT)
    emit('open')
  },
})

function onPrimary() {
  close({ restoreFocus: true })
  emit('primary')
}

function choose(id: string) {
  close({ restoreFocus: true })
  emit('choose', id)
}
</script>

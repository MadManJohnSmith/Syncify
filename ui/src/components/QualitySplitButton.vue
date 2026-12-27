<template>
  <span ref="root" class="relative inline-flex items-stretch">
    <button
      type="button"
      :data-testid="testid"
      :disabled="disabled"
      :title="title"
      :aria-busy="busy || undefined"
      :class="[buttonClass, 'rounded-r-none']"
      @click="choose(undefined)"
    >
      <slot />
    </button>
    <button
      type="button"
      :data-testid="testid ? `${testid}-quality` : 'quality-menu-toggle'"
      :disabled="disabled"
      aria-haspopup="menu"
      :aria-expanded="open"
      aria-label="Choose the quality for this download"
      title="Choose the quality for this download"
      :class="[buttonClass, 'rounded-l-none px-1 ml-px']"
      @click="toggle"
    >
      <AppIcon :name="ICONS.nav.expand" size="sm" />
    </button>

    <div
      v-if="open"
      role="menu"
      data-testid="quality-menu"
      :class="[
        'absolute right-0 z-40 w-64 rounded-xl border border-line bg-elevated p-2 text-left font-normal whitespace-normal shadow-xl',
        opensUp ? 'bottom-full mb-1' : 'top-full mt-1',
      ]"
    >
      <p class="px-2 py-1 text-[10px] font-bold uppercase tracking-wider text-ink-2">Quality for this download</p>
      <button
        type="button"
        role="menuitem"
        data-testid="quality-option-default"
        class="w-full rounded-lg px-2 py-2 text-left target-min hover:bg-surface"
        @click="choose(undefined)"
      >
        <span class="block text-xs font-semibold text-ink">Default</span>
        <span class="block text-[11px] text-ink-2">Follow Settings</span>
      </button>
      <button
        v-for="option in options"
        :key="option.value"
        type="button"
        role="menuitem"
        :data-testid="`quality-option-${option.value}`"
        :disabled="option.disabled"
        class="w-full rounded-lg px-2 py-2 text-left target-min hover:bg-surface disabled:opacity-40 disabled:cursor-not-allowed"
        @click="choose(option.value)"
      >
        <span class="block text-xs font-semibold text-ink">{{ option.label }}</span>
        <span class="block text-[11px] text-ink-2">{{ option.description }}</span>
      </button>
      <p class="border-t border-line mt-1 px-2 pt-2 text-[11px] text-ink-2">
        Per-service limits in Settings still apply. Tracks already queued keep their quality.
      </p>
    </div>
  </span>
</template>

<script setup lang="ts">
/**
 * #767: botón partido de descarga. El botón usa la calidad de Ajustes
 * (`choose` sin valor); la flecha deja pedir otra para ese trabajo.
 */
import { computed, onBeforeUnmount, ref } from 'vue'
import { AppIcon } from '@/components/ui'
import { ICONS } from '@/design/icons'
import { getGlobalMaxQuality } from '@/api/settings'
import { JOB_QUALITY_OPTIONS, isAboveCeiling, qualityName, type JobQuality } from '@/utils/downloadQuality'

const props = withDefaults(
  defineProps<{
    testid?: string
    title?: string
    disabled?: boolean
    busy?: boolean
    /** Clases comunes a las dos mitades. */
    buttonClass?: string
    /** `auto`: hacia arriba salvo que arriba no quepa (L-84). */
    placement?: 'down' | 'up' | 'auto'
  }>(),
  { testid: undefined, title: undefined, buttonClass: '', placement: 'down' },
)

const emit = defineEmits<{
  (e: 'choose', quality: JobQuality | undefined): void
}>()

const root = ref<HTMLElement | null>(null)
const open = ref(false)
const ceiling = ref<string>('any')
const opensUp = ref(props.placement === 'up')
/** Alto aproximado del menú: con menos sitio encima, se abre hacia abajo. */
const MENU_HEIGHT = 360

const options = computed(() =>
  JOB_QUALITY_OPTIONS.map((option) => {
    const disabled = isAboveCeiling(option.value, ceiling.value)
    return {
      ...option,
      disabled,
      description: disabled ? `Above your Settings limit (${qualityName(ceiling.value)})` : option.description,
    }
  }),
)

function onOutside(event: Event) {
  if (event instanceof KeyboardEvent) {
    if (event.key === 'Escape') close()
  } else if (!root.value?.contains(event.target as Node)) {
    close()
  }
}

function close() {
  open.value = false
  document.removeEventListener('click', onOutside, true)
  document.removeEventListener('keydown', onOutside, true)
}

async function toggle() {
  if (open.value) {
    close()
    return
  }
  opensUp.value = props.placement === 'up'
    || (props.placement === 'auto' && (root.value?.getBoundingClientRect().top ?? 0) > MENU_HEIGHT)
  open.value = true
  document.addEventListener('click', onOutside, true)
  document.addEventListener('keydown', onOutside, true)
  // Se lee al abrir: el tope puede haber cambiado en Ajustes.
  ceiling.value = (await getGlobalMaxQuality()) || 'any'
}

function choose(quality: JobQuality | undefined) {
  close()
  emit('choose', quality)
}

onBeforeUnmount(close)
</script>

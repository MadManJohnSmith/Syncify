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
      :class="[buttonClass, 'rounded-l-none !px-1 ml-px']"
      @click="toggle"
    >
      <span class="material-symbols-outlined text-[16px]">expand_more</span>
    </button>

    <div
      v-if="open"
      role="menu"
      data-testid="quality-menu"
      :class="[
        'absolute right-0 z-40 w-64 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark p-1.5 text-left font-normal whitespace-normal',
        placement === 'up' ? 'bottom-full mb-1' : 'top-full mt-1',
      ]"
    >
      <p class="px-2 py-1 text-[10px] font-bold uppercase tracking-wider text-text-secondary">Quality for this download</p>
      <button
        type="button"
        role="menuitem"
        data-testid="quality-option-default"
        class="w-full rounded-lg px-2 py-1.5 text-left hover:bg-gray-100 dark:hover:bg-surface-highlight"
        @click="choose(undefined)"
      >
        <span class="block text-xs font-semibold text-gray-900 dark:text-white">Default</span>
        <span class="block text-[11px] text-text-secondary">Follow Settings</span>
      </button>
      <button
        v-for="option in options"
        :key="option.value"
        type="button"
        role="menuitem"
        :data-testid="`quality-option-${option.value}`"
        :disabled="option.disabled"
        class="w-full rounded-lg px-2 py-1.5 text-left hover:bg-gray-100 dark:hover:bg-surface-highlight disabled:opacity-40 disabled:cursor-not-allowed"
        @click="choose(option.value)"
      >
        <span class="block text-xs font-semibold text-gray-900 dark:text-white">{{ option.label }}</span>
        <span class="block text-[11px] text-text-secondary">{{ option.description }}</span>
      </button>
      <p class="border-t border-gray-200 dark:border-border-dark mt-1 px-2 pt-1.5 text-[11px] text-text-secondary">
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
    placement?: 'down' | 'up'
  }>(),
  { testid: undefined, title: undefined, buttonClass: '', placement: 'down' },
)

const emit = defineEmits<{
  (e: 'choose', quality: JobQuality | undefined): void
}>()

const root = ref<HTMLElement | null>(null)
const open = ref(false)
const ceiling = ref<string>('any')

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

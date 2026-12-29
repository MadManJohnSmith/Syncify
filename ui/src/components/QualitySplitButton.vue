<template>
  <SplitActionButton
    :options="options"
    :testid="testid"
    :title="title"
    menu-label="Choose the quality for this download"
    :disabled="disabled"
    :busy="busy"
    :button-class="buttonClass"
    :placement="placement"
    menu-class="w-64"
    menu-testid="quality-menu"
    :trigger-testid="testid ? `${testid}-quality` : 'quality-menu-toggle'"
    @primary="emit('choose', undefined)"
    @choose="onChoose"
    @open="refreshCeiling"
  >
    <slot />
    <template #menu-header>
      <p class="px-2 py-1 text-[10px] font-bold uppercase tracking-wider text-ink-2">Quality for this download</p>
    </template>
    <template #menu-footer>
      <p class="border-t border-line mt-1 px-2 pt-2 text-[11px] text-ink-2">
        Per-service limits in Settings still apply. Tracks already queued keep their quality.
      </p>
    </template>
  </SplitActionButton>
</template>

<script setup lang="ts">
/**
 * #767: botón partido de descarga. El botón usa la calidad de Ajustes
 * (`choose` sin valor); la flecha deja pedir otra para ese trabajo.
 */
import { computed, ref } from 'vue'
import { SplitActionButton, type SplitActionOption } from '@/components/ui'
import { getGlobalMaxQuality } from '@/api/settings'
import { JOB_QUALITY_OPTIONS, isAboveCeiling, qualityName, type JobQuality } from '@/utils/downloadQuality'

const DEFAULT_OPTION_ID = 'default'

withDefaults(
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

const ceiling = ref<string>('any')

const options = computed<SplitActionOption[]>(() => [
  {
    id: DEFAULT_OPTION_ID,
    label: 'Default',
    description: 'Follow Settings',
    testid: 'quality-option-default',
  },
  ...JOB_QUALITY_OPTIONS.map((option) => {
    const disabled = isAboveCeiling(option.value, ceiling.value)
    return {
      id: option.value,
      label: option.label,
      description: disabled ? `Above your Settings limit (${qualityName(ceiling.value)})` : option.description,
      disabled,
      testid: `quality-option-${option.value}`,
    }
  }),
])

function refreshCeiling() {
  // Se lee al abrir: el tope puede haber cambiado en Ajustes.
  void getGlobalMaxQuality().then((value) => {
    ceiling.value = value || 'any'
  })
}

function onChoose(id: string) {
  emit('choose', id === DEFAULT_OPTION_ID ? undefined : (id as JobQuality))
}
</script>

<template>
  <div class="mb-2">
    <div class="flex justify-between text-xs mb-1">
      <div>
        <div class="flex items-center gap-2">
          <label :for="sliderId" class="text-ink font-medium block">{{ label }}</label>
          <span
            v-if="tooltip"
            class="relative group/slider-tip inline-flex items-center"
          >
            <span
              class="inline-flex items-center justify-center w-4 h-4 rounded-full bg-elevated text-ink-2 group-hover/slider-tip:bg-accent-soft group-hover/slider-tip:text-accent-ink text-[10px] font-bold cursor-help transition-colors"
            >?</span>
            <span
              :id="tooltipId"
              role="tooltip"
              class="absolute left-1/2 -translate-x-1/2 bottom-full mb-2 hidden group-hover/slider-tip:block z-40 w-64 p-2 text-xs font-normal normal-case text-ink bg-surface border border-line rounded-lg shadow-xl pointer-events-none"
            >
              {{ tooltip }}
            </span>
          </span>
        </div>
        <span v-if="subtitle" :id="subtitleId" class="text-ink-2 scale-90 origin-top-left block">{{ subtitle }}</span>
      </div>
      <span class="text-accent-ink font-bold">{{ modelValue }}</span>
    </div>
    <input
      :id="sliderId"
      type="range"
      :aria-describedby="describedBy"
      :aria-valuetext="ariaValueText"
      class="w-full h-2 bg-elevated rounded-lg appearance-none cursor-pointer accent-accent mt-1"
      :min="min ?? 0"
      :max="max ?? 10"
      :step="step ?? 1"
      :value="modelValue"
      @input="$emit('update:modelValue', Number(($event.target as HTMLInputElement).value))"
    >
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { nextTooltipId } from '@/components/settings/tooltipId'
import { nextFormId } from '@/utils/formId'
import { formatScaleValuetext } from '@/utils/sliderValuetext'

const props = withDefaults(
  defineProps<{
    id?: string
    label: string
    modelValue: number
    subtitle?: string
    tooltip?: string
    min?: number
    max?: number
    step?: number
    unit?: string
    formatValueText?: (value: number, min: number, max: number) => string
  }>(),
  {
    subtitle: '',
    tooltip: '',
    min: 0,
    max: 10,
    step: 1,
    unit: '',
    formatValueText: undefined,
  }
)
defineEmits(['update:modelValue'])

const fallbackId = nextFormId('slider-input')
const sliderId = computed(() => props.id?.trim() || fallbackId)
const subtitleId = computed(() => `${sliderId.value}-subtitle`)
const tooltipId = nextTooltipId('slider-tip')
const describedBy = computed(() => {
  const ids: string[] = []
  if (props.tooltip) ids.push(tooltipId)
  if (props.subtitle) ids.push(subtitleId.value)
  return ids.length ? ids.join(' ') : undefined
})
const ariaValueText = computed(() => {
  if (props.formatValueText) {
    const custom = props.formatValueText(props.modelValue, props.min, props.max).trim()
    if (custom) return custom
  }
  const trimmedUnit = props.unit.trim()
  if (trimmedUnit) {
    return trimmedUnit === '%' ? `${props.modelValue}%` : `${props.modelValue} ${trimmedUnit}`
  }
  return formatScaleValuetext(props.modelValue, props.max)
})
</script>

<template>
  <div>
    <label v-if="label" :for="selectId" class="block text-sm font-medium text-ink mb-2">{{ label }}</label>
    <div class="relative">
      <select
        :id="selectId"
        :value="modelValue"
        :aria-invalid="ariaInvalid"
        :aria-required="required || undefined"
        :aria-describedby="describedBy"
        @change="handleChange"
        :class="[
          'w-full px-3 py-2 bg-surface border rounded-lg text-ink text-sm focus:ring-2 outline-none appearance-none cursor-pointer',
          isInvalid
            ? 'border-error focus:ring-error focus:border-error'
            : 'border-line focus:ring-accent focus:border-transparent',
        ]"
      >
        <option v-for="opt in options" :key="typeof opt === 'string' ? opt : opt.value" :value="typeof opt === 'string' ? opt : opt.value">
          {{ typeof opt === 'string' ? opt : opt.label }}
        </option>
      </select>
      <div class="absolute inset-y-0 right-0 flex items-center px-2 pointer-events-none text-ink-3">
        <span class="material-symbols-outlined text-[20px]">expand_more</span>
      </div>
    </div>
    <div aria-live="assertive" aria-atomic="true">
      <p v-if="isInvalid" :id="errorId" role="alert" class="mt-1 text-xs text-error">{{ error }}</p>
    </div>
    <p v-if="subtitle" :id="subtitleId" class="mt-1 text-xs text-ink-2">{{ subtitle }}</p>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { nextFormId } from '@/utils/formId'
import { useFieldError } from '@/composables/useFieldError'

const props = defineProps<{
  id?: string
  label?: string
  subtitle?: string
  options: (string | { label: string; value: any })[]
  modelValue: any
  error?: string
  required?: boolean
}>()

const emit = defineEmits(['update:modelValue', 'change'])

const fallbackId = nextFormId('base-select')
const selectId = computed(() => props.id?.trim() || fallbackId)
const subtitleId = computed(() => `${selectId.value}-subtitle`)
const { errorId, isInvalid, ariaInvalid, describedBy } = useFieldError({
  fieldId: selectId,
  error: () => props.error,
  describedBy: () => (props.subtitle ? subtitleId.value : undefined),
})

const handleChange = (event: Event) => {
  const value = (event.target as HTMLSelectElement).value
  emit('update:modelValue', value)
  emit('change', value)
}
</script>

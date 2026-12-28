<template>
  <div>
    <label v-if="label" :for="inputId" class="block text-sm font-medium text-ink mb-2">{{ label }}</label>
    <input
      :id="inputId"
      :type="type || 'text'"
      :value="modelValue"
      :placeholder="placeholder"
      :aria-invalid="ariaInvalid"
      :aria-required="required || undefined"
      :aria-describedby="describedBy"
      @input="handleInput($event, false)"
      @change="handleInput($event, true)"
      :class="[
        'w-full px-3 py-2 bg-surface border rounded-lg text-ink text-sm placeholder:text-ink-3 focus:ring-2 outline-none transition-all',
        isInvalid
          ? 'border-error focus:ring-error focus:border-error'
          : 'border-line focus:ring-accent focus:border-transparent',
      ]"
    />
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
  modelValue: any
  placeholder?: string
  subtitle?: string
  type?: string
  error?: string
  required?: boolean
}>()

const emit = defineEmits(['update:modelValue', 'change'])

const fallbackId = nextFormId('base-input')
const inputId = computed(() => props.id?.trim() || fallbackId)
const subtitleId = computed(() => `${inputId.value}-subtitle`)
const { errorId, isInvalid, ariaInvalid, describedBy } = useFieldError({
  fieldId: inputId,
  error: () => props.error,
  describedBy: () => (props.subtitle ? subtitleId.value : undefined),
})

const handleInput = (event: Event, isChange: boolean) => {
  const val = (event.target as HTMLInputElement).value
  const parsedVal = props.type === 'number' ? Number(val) : val
  if (isChange) {
    emit('change', parsedVal)
  } else {
    emit('update:modelValue', parsedVal)
  }
}
</script>

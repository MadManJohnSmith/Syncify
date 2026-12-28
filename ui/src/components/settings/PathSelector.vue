<template>
  <div class="space-y-2">
    <div class="flex items-center justify-between">
      <label :for="inputId" class="block text-sm font-medium text-ink">{{ label }}</label>
      <span role="status" aria-live="polite" aria-atomic="true" data-testid="path-status-live">
        <span v-if="isValidating" class="text-xs text-ink-2 flex items-center gap-1" data-testid="path-validating">
          <AppIcon name="sync" class="text-[14px] animate-spin" />
          Validating...
        </span>
        <span v-else-if="validationStatus && validationStatus.valid" class="text-xs flex items-center gap-1 text-ok" data-testid="path-status">
          <AppIcon name="check_circle" class="text-[14px]" />
          {{ validationStatus.message }}
        </span>
      </span>
      <span v-if="!isValidating && validationStatus && !validationStatus.valid" class="text-xs flex items-center gap-1 text-warn" aria-hidden="true" data-testid="path-status">
        <AppIcon name="warning" class="text-[14px]" />
        {{ validationStatus.message }}
      </span>
    </div>

    <div class="flex gap-2">
      <div class="relative flex-1">
        <input 
          :id="inputId"
          type="text"
          :value="currentValue"
          :aria-invalid="isInvalid"
          :aria-describedby="describedBy"
          @input="handleInput"
          @blur="handleBlur"
          :placeholder="placeholder || 'Select directory...'"
          :disabled="disabled"
          :class="[
            'w-full px-3 py-2 bg-shell border rounded-lg text-sm text-ink font-mono placeholder:text-ink-3 focus:ring-2 focus-visible:outline-2 focus-visible:outline-transparent transition-all disabled:opacity-60 disabled:cursor-not-allowed',
            validationStatus && !validationStatus.valid 
              ? 'border-warn focus:ring-warn focus:border-warn' 
              : 'border-line focus:ring-accent focus:border-accent'
          ]"
        />
      </div>

      <button 
        type="button"
        @click="handleBrowse"
        :disabled="disabled || isBrowsing"
        class="min-h-8 px-4 py-2 bg-surface border border-line-control hover:bg-elevated text-ink rounded-lg text-sm font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed flex items-center gap-2 shrink-0"
      >
        <AppIcon name="folder_open" class="text-[18px]" />
        <span>{{ isBrowsing ? 'Selecting...' : 'Browse...' }}</span>
      </button>

      <IconButton
        v-if="hasReset"
        @click="handleReset"
        :disabled="disabled"
        class="min-h-8 px-3 py-2 bg-surface border border-line-control hover:bg-elevated text-ink rounded-lg transition-colors disabled:opacity-50 shrink-0 flex items-center justify-center"
        label="Reset to Default Path"
        icon="restart_alt"
        icon-class="text-[20px]"
      />
    </div>

    <!-- Error / validation feedback message (persistent assertive live region) -->
    <div role="alert" aria-live="assertive" aria-atomic="true" data-testid="path-error-live">
      <p v-if="validationStatus && !validationStatus.valid" :id="errorId" class="text-xs text-warn flex items-center gap-1" data-testid="path-error-msg">
        <AppIcon name="error" class="text-[14px]" />
        {{ validationStatus.message }}
      </p>
    </div>
    <p v-if="!(validationStatus && !validationStatus.valid) && subtitle" :id="subtitleId" class="text-xs text-ink-2">{{ subtitle }}</p>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { open } from '@tauri-apps/plugin-dialog'
import { validateDirectoryPath } from '@/api/settings'
import AppIcon from '@/components/AppIcon.vue'
import IconButton from '@/components/IconButton.vue'
import { nextFormId } from '@/utils/formId'

const props = defineProps<{
  id?: string
  label: string
  modelValue?: string
  defaultPath?: string
  placeholder?: string
  subtitle?: string
  hasReset?: boolean
  disabled?: boolean
}>()

const fallbackId = nextFormId('path-selector')
const inputId = computed(() => props.id?.trim() || fallbackId)
const errorId = computed(() => `${inputId.value}-error`)
const subtitleId = computed(() => `${inputId.value}-subtitle`)

const emit = defineEmits<{
  (e: 'update:modelValue', value: string): void
  (e: 'change', value: string): void
  (e: 'reset'): void
}>()

const isBrowsing = ref(false)
const isValidating = ref(false)
const localValue = ref('')
const validationStatus = ref<{ valid: boolean; message: string } | null>(null)
const isInvalid = computed(() => Boolean(validationStatus.value && !validationStatus.value.valid))
const describedBy = computed(() => {
  if (isInvalid.value) return errorId.value
  if (props.subtitle) return subtitleId.value
  return undefined
})

const currentValue = computed(() => {
  if (props.modelValue !== undefined && props.modelValue !== '') {
    return props.modelValue
  }
  if (localValue.value !== '') {
    return localValue.value
  }
  return props.defaultPath || ''
})

/**
 * Check if the given path is an absolute path (POSIX or Windows).
 */
function isAbsolutePath(path: string): boolean {
  const trimmed = path.trim()
  if (!trimmed) return false
  // POSIX absolute
  if (trimmed.startsWith('/')) return true
  // Windows drive letter: e.g. C:\ or C:/
  if (/^[a-zA-Z]:[\\/]/.test(trimmed)) return true
  // Windows UNC: e.g. \\server\share
  if (/^[\\/]{2}[^\\/]+[\\/]+[^\\/]+/.test(trimmed)) return true
  return false
}

/**
 * Validate path format and filesystem accessibility via Tauri IPC.
 */
async function validatePath(path: string): Promise<boolean> {
  if (props.disabled) {
    validationStatus.value = null
    return true
  }

  const trimmed = path.trim()
  if (!trimmed) {
    validationStatus.value = { valid: false, message: 'Path is required' }
    return false
  }
  if (trimmed.length > 255) {
    validationStatus.value = { valid: false, message: 'Path exceeds 255 characters' }
    return false
  }
  if (!isAbsolutePath(trimmed)) {
    validationStatus.value = { valid: false, message: 'Path must be an absolute path' }
    return false
  }

  isValidating.value = true
  try {
    const res = await validateDirectoryPath(trimmed)
    if (!res.valid) {
      validationStatus.value = {
        valid: false,
        message: res.error_message || 'Directory path is invalid or inaccessible',
      }
      return false
    } else {
      validationStatus.value = {
        valid: true,
        message: 'Valid directory',
      }
      return true
    }
  } catch (err: any) {
    validationStatus.value = {
      valid: false,
      message: err?.message || 'Filesystem validation failed',
    }
    return false
  } finally {
    isValidating.value = false
  }
}

watch(() => props.modelValue, (newVal) => {
  if (newVal !== undefined) {
    localValue.value = newVal
  }
  if (!props.disabled && currentValue.value.trim()) {
    validatePath(currentValue.value)
  } else {
    validationStatus.value = null
  }
}, { immediate: true })

let debounceTimer: ReturnType<typeof setTimeout> | null = null

function handleInput(e: Event) {
  const val = (e.target as HTMLInputElement).value
  localValue.value = val
  emit('update:modelValue', val)

  if (debounceTimer) clearTimeout(debounceTimer)
  debounceTimer = setTimeout(() => {
    validatePath(val)
  }, 300)
}

async function handleBlur() {
  const val = currentValue.value
  const isValid = await validatePath(val)
  if (isValid) {
    emit('change', val)
  }
}

async function handleBrowse() {
  if (isBrowsing.value || props.disabled) return
  isBrowsing.value = true
  try {
    const selected = await open({
      directory: true,
      multiple: false,
      title: `Select ${props.label}`,
      defaultPath: currentValue.value || undefined,
    })

    if (selected && typeof selected === 'string') {
      const isValid = await validatePath(selected)
      if (isValid) {
        localValue.value = selected
        emit('update:modelValue', selected)
        emit('change', selected)
      }
    }
  } catch (err) {
    console.error(`[PathSelector] Error browsing directory for ${props.label}:`, err)
  } finally {
    isBrowsing.value = false
  }
}

async function handleReset() {
  if (props.defaultPath) {
    localValue.value = props.defaultPath
    emit('update:modelValue', props.defaultPath)
    const isValid = await validatePath(props.defaultPath)
    if (isValid) {
      emit('change', props.defaultPath)
    }
  }
  emit('reset')
}

defineExpose({
  validationStatus,
  isValidating,
  validatePath,
  isAbsolutePath,
  currentValue,
})
</script>

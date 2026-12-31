<template>
  <section id="appearance-composition" class="space-y-4" data-testid="composition-settings">
    <div class="flex flex-col gap-1">
      <SectionHeading class="text-base font-semibold text-ink">Rendering composition</SectionHeading>
      <p class="text-xs text-ink-2">
        How WebKitGTK paints the window. The mode is stored and applied the next time
        Syncify starts; changing it never edits configuration by hand.
      </p>
    </div>

    <p v-if="loading" class="text-sm text-ink-2" data-testid="composition-loading">
      Loading composition mode…
    </p>

    <template v-else>
      <fieldset :disabled="saving" class="grid grid-cols-1 md:grid-cols-3 gap-3">
        <legend class="sr-only">Composition mode</legend>
        <label
          v-for="option in options"
          :key="option.id"
          :data-testid="`composition-mode-${option.id}`"
          :class="[
            'p-4 rounded-xl bg-surface border transition-shadow cursor-pointer',
            selected === option.id ? 'border-transparent ring-2 ring-accent' : 'border-line',
            saving ? 'cursor-not-allowed bg-shell text-ink-2' : ''
          ]"
        >
          <span class="flex items-start justify-between gap-3">
            <span class="text-sm font-semibold text-ink">{{ option.label }}</span>
            <span
              v-if="selected === option.id"
              class="material-symbols-outlined text-accent text-[20px] shrink-0"
              title="Selected mode"
            >check_circle</span>
          </span>
          <input
            v-model="selected"
            type="radio"
            name="composition-mode"
            class="sr-only"
            :value="option.id"
            :data-testid="`composition-mode-input-${option.id}`"
          >
          <span class="block text-xs text-ink-2 mt-1">{{ option.summary }}</span>
        </label>
      </fieldset>

      <div
        v-if="restartRequired"
        class="flex items-start gap-2 p-3 rounded-lg bg-warn/10 border border-warn/30 text-ink"
        role="status"
        data-testid="composition-restart-notice"
      >
        <span class="material-symbols-outlined text-[18px] text-warn">restart_alt</span>
        <p class="text-sm">
          Restart Syncify to apply the new composition mode. Until then the previous
          mode keeps running.
        </p>
      </div>
      <p
        v-else-if="savedOnce"
        class="text-sm text-ink-2"
        role="status"
        data-testid="composition-saved-note"
      >
        Mode saved. It already matches the one running.
      </p>

      <div class="flex items-center gap-3">
        <span class="text-xs text-ink-2" data-testid="composition-current-mode">
          Stored: {{ modeLabel(savedMode) }}
        </span>
      </div>

      <p
        v-if="error"
        class="text-sm text-error"
        role="alert"
        data-testid="composition-error"
      >
        {{ error }}
      </p>
    </template>
  </section>
</template>

<script lang="ts">
import { formatActionError } from '@/composables/useActionError'
// S-20: el modo con el que arrancó este proceso es el primero que se leyó en la
// sesión; guardar y volver a la pestaña no lo cambia.
let runningMode: import('@/api/types').CompositionMode | null = null
</script>

<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { SectionHeading } from '@/components/ui'
import {
  COMPOSITION_MODE_OPTIONS,
  getCompositionMode,
  setCompositionMode,
} from '@/api/composition'
import type { CompositionMode } from '@/api/types'

const options = COMPOSITION_MODE_OPTIONS
const selected = ref<CompositionMode>('compatible')
// Mode loaded at mount: what this process is running with, as far as the
// preference is concerned. Comparing against it is what makes the restart
// notice appear only when the saved mode actually differs from the running one.
const appliedMode = ref<CompositionMode>('compatible')
const savedMode = ref<CompositionMode>('compatible')
const loading = ref(true)
const saving = ref(false)
const savedOnce = ref(false)
const error = ref<string | null>(null)

const restartRequired = computed(() => savedMode.value !== appliedMode.value)

function modeLabel(mode: CompositionMode): string {
  return options.find(option => option.id === mode)?.label ?? mode
}

function messageOf(err: unknown): string {
  return formatActionError(err)
}

onMounted(async () => {
  try {
    const mode = await getCompositionMode()
    selected.value = mode
    runningMode ??= mode
    appliedMode.value = runningMode
    savedMode.value = mode
    error.value = null
  } catch (err) {
    error.value = `Could not load the composition mode: ${messageOf(err)}`
  } finally {
    loading.value = false
  }
})

// #758: un solo patrón de guardado — elegir un modo lo guarda al instante; no hay
// botón de guardar.
watch(selected, () => {
  void save()
})

async function save() {
  if (saving.value || selected.value === savedMode.value) return
  saving.value = true
  try {
    const mode = await setCompositionMode(selected.value)
    savedMode.value = mode
    selected.value = mode
    savedOnce.value = true
    error.value = null
  } catch (err) {
    error.value = `Could not save the composition mode: ${messageOf(err)}`
    selected.value = savedMode.value
  } finally {
    saving.value = false
  }
}
</script>

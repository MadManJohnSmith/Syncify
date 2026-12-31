<template>
  <!-- Barra de avance de la pista, compartida por el reproductor de la barra
       lateral y el de pantalla completa. Es un `input range` nativo (teclado,
       lector de pantalla y arrastre gratis); el relleno de acento sale de
       `--seek-fill`. La variante `thin` es una línea de 3px cuyo tirador solo
       aparece al pasar el cursor o con foco. PL-54: solo busca al soltar; las
       flechas saltan 5 s. -->
  <input
    type="range"
    class="seek-bar"
    :class="`seek-bar--${variant}`"
    min="0"
    :max="max"
    step="1"
    :value="shownValue"
    :disabled="disabled || max <= 0"
    :aria-label="label"
    :aria-valuetext="valueText"
    :style="{ '--seek-fill': `${fillPct}%` }"
    @input="onInput"
    @change="onChange"
    @pointerup="onRelease"
    @pointercancel="onRelease"
    @touchend="onRelease"
    @keydown="onKeydown"
    @blur="dragValue = null"
  />
</template>

<script setup lang="ts">
import { computed, ref } from 'vue'
import { PLAYBACK_SEEK_STEP_SEC } from '@/composables/useKeyboardShortcuts'
import { formatClock } from '@/utils/clock'

const props = withDefaults(defineProps<{
  /** Posición actual en segundos. */
  value: number
  /** Duración total en segundos; sin ella la barra queda inactiva. */
  max: number
  label?: string
  variant?: 'thin' | 'regular'
  disabled?: boolean
}>(), {
  label: 'Playback position',
  variant: 'regular',
  disabled: false,
})

const emit = defineEmits<{ (e: 'seek', sec: number): void }>()

const max = computed(() => (Number.isFinite(props.max) && props.max > 0 ? props.max : 0))
const clampedValue = computed(() => {
  if (!Number.isFinite(props.value) || max.value <= 0) return 0
  return Math.min(max.value, Math.max(0, props.value))
})
/** Mientras se arrastra, el mando sigue a la mano y no a los ticks del motor. */
const dragValue = ref<number | null>(null)
const shownValue = computed(() => dragValue.value ?? clampedValue.value)
const fillPct = computed(() => (max.value > 0 ? (shownValue.value / max.value) * 100 : 0))
const valueText = computed(() => `${formatClock(shownValue.value)} of ${formatClock(max.value)}`)

function inputSeconds(event: Event): number | null {
  const sec = Number((event.target as HTMLInputElement).value)
  return Number.isFinite(sec) ? sec : null
}

function onInput(event: Event) {
  dragValue.value = inputSeconds(event)
}

function onChange(event: Event) {
  const sec = inputSeconds(event)
  dragValue.value = null
  if (sec !== null) emit('seek', sec)
}

/**
 * Soltar donde empezó el arrastre puede no emitir `change`: el mando se libera
 * igual. Se aplaza para que un `change` que sí llegue lea antes el valor.
 */
function onRelease() {
  setTimeout(() => { dragValue.value = null })
}

const KEY_STEPS: Record<string, number> = {
  ArrowLeft: -PLAYBACK_SEEK_STEP_SEC,
  ArrowDown: -PLAYBACK_SEEK_STEP_SEC,
  ArrowRight: PLAYBACK_SEEK_STEP_SEC,
  ArrowUp: PLAYBACK_SEEK_STEP_SEC,
}

function onKeydown(event: KeyboardEvent) {
  const step = KEY_STEPS[event.key]
  if (step === undefined || event.ctrlKey || event.metaKey || event.altKey) return
  event.preventDefault()
  emit('seek', Math.min(max.value, Math.max(0, clampedValue.value + step)))
}
</script>

<style scoped>
.seek-bar {
  --seek-h: 6px;
  --seek-thumb: 14px;
  -webkit-appearance: none;
  appearance: none;
  display: block;
  width: 100%;
  height: var(--seek-h);
  margin: 0;
  border-radius: 999px;
  background: linear-gradient(
    to right,
    var(--accent) 0 var(--seek-fill, 0%),
    var(--border-strong, var(--border)) var(--seek-fill, 0%) 100%
  );
  cursor: pointer;
  transition: height var(--motion-fast) var(--motion-ease);
}

.seek-bar--thin {
  --seek-h: 3px;
  --seek-thumb: 10px;
}

.seek-bar--thin:hover,
.seek-bar--thin:focus-visible {
  --seek-h: 5px;
}

.seek-bar:disabled {
  cursor: default;
  opacity: 0.5;
}

.seek-bar:focus-visible {
  outline: var(--focus-outline);
  outline-offset: 3px;
}

.seek-bar::-webkit-slider-thumb {
  -webkit-appearance: none;
  appearance: none;
  width: var(--seek-thumb);
  height: var(--seek-thumb);
  border-radius: 999px;
  background: var(--accent);
  border: 2px solid var(--surface-1);
  transition: transform var(--motion-fast) var(--motion-ease);
}

.seek-bar::-moz-range-thumb {
  width: var(--seek-thumb);
  height: var(--seek-thumb);
  border-radius: 999px;
  background: var(--accent);
  border: 2px solid var(--surface-1);
  transition: transform var(--motion-fast) var(--motion-ease);
}

/* En la línea fina el tirador se esconde hasta que el usuario la toca. */
.seek-bar--thin::-webkit-slider-thumb { transform: scale(0); }
.seek-bar--thin::-moz-range-thumb { transform: scale(0); }
.seek-bar--thin:hover::-webkit-slider-thumb,
.seek-bar--thin:focus-visible::-webkit-slider-thumb { transform: scale(1); }
.seek-bar--thin:hover::-moz-range-thumb,
.seek-bar--thin:focus-visible::-moz-range-thumb { transform: scale(1); }
.seek-bar:disabled::-webkit-slider-thumb { transform: scale(0); }
.seek-bar:disabled::-moz-range-thumb { transform: scale(0); }

@media (forced-colors: active) {
  .seek-bar {
    -webkit-appearance: auto;
    appearance: auto;
    height: auto;
    background: none;
    accent-color: Highlight;
  }

  .seek-bar:focus-visible {
    outline: var(--focus-outline);
    outline-offset: 3px;
  }

  .seek-bar::-webkit-slider-thumb {
    -webkit-appearance: auto;
    appearance: auto;
    background: Highlight;
    border-color: Highlight;
  }

  .seek-bar::-moz-range-thumb {
    background: Highlight;
    border-color: Highlight;
  }

  .seek-bar--thin::-webkit-slider-thumb {
    transform: scale(1);
  }

  .seek-bar--thin::-moz-range-thumb {
    transform: scale(1);
  }
}
</style>

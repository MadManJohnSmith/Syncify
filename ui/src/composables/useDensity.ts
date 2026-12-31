import { nextTick, ref } from 'vue'
import { invokeCommand } from '@/api/tauri'
import { saveSetting } from '@/api/settings'
import { motionMs } from '@/design/motion'
import {
  DENSITY_MODES,
  DESIGN_SYSTEM_DEFAULT_DENSITY,
  type DensityMode,
} from '@/design/system'

export const DENSITY_STORAGE_KEY = 'syncify.density'

function isDensityMode(value: unknown): value is DensityMode {
  return typeof value === 'string' && (DENSITY_MODES as readonly string[]).includes(value)
}

function applyDensityToDom(mode: DensityMode): void {
  if (typeof document === 'undefined' || !document.documentElement) return
  document.documentElement.dataset.density = mode
  document.documentElement.classList.toggle('density-compact', mode === 'compact')
}

function readInitialDensity(): DensityMode {
  if (typeof document !== 'undefined' && document.documentElement) {
    const fromDom = document.documentElement.dataset.density
    if (isDensityMode(fromDom)) return fromDom
  }
  try {
    if (typeof localStorage !== 'undefined') {
      const fromStorage = localStorage.getItem(DENSITY_STORAGE_KEY)
      if (isDensityMode(fromStorage)) return fromStorage
    }
  } catch {
    /* localStorage unavailable */
  }
  return DESIGN_SYSTEM_DEFAULT_DENSITY
}

const density = ref<DensityMode>(readInitialDensity())
applyDensityToDom(density.value)

/** Resolves to false when the saved value could not be read. */
async function syncFromBackend(): Promise<boolean> {
  try {
    const res = await invokeCommand<Record<string, string>>('get_kv_settings', {
      keys: [DENSITY_STORAGE_KEY],
    })
    const backendValue = res && typeof res === 'object' ? res[DENSITY_STORAGE_KEY] : undefined
    const nextDensity: DensityMode = isDensityMode(backendValue)
      ? backendValue
      : DESIGN_SYSTEM_DEFAULT_DENSITY
    density.value = nextDensity
    applyDensityToDom(nextDensity)
    try {
      if (typeof localStorage !== 'undefined') {
        localStorage.setItem(DENSITY_STORAGE_KEY, nextDensity)
      }
    } catch {
      /* localStorage unavailable */
    }
  } catch (err) {
    console.debug('[useDensity] Could not sync density from backend:', err)
    return false
  }
  return true
}

if (typeof window !== 'undefined') {
  queueMicrotask(() => {
    void syncFromBackend()
  })
}

let fallbackTimer: ReturnType<typeof setTimeout> | null = null
let pendingApply: (() => void) | null = null

function flushPendingApply(): void {
  if (fallbackTimer !== null) clearTimeout(fallbackTimer)
  fallbackTimer = null
  const apply = pendingApply
  pendingApply = null
  apply?.()
}

/**
 * Cambia la densidad con un fundido corto en vez de un salto. Toda la ventana
 * cambia de golpe (espaciado, tipografía y alto de filas de las listas
 * virtuales), así que no se anima propiedad a propiedad: la app baja de
 * opacidad, se aplica el cambio y vuelve. No se usan View Transitions:
 * WebKitGTK 2.52 cierra la app con SIGSEGV al llamar a
 * `document.startViewTransition` (reproducido en el e2e page_skeleton). La duración sale de
 * `--motion-density`; con movimiento reducido vale 0 y el cambio es inmediato.
 */
function swapDensity(apply: () => void): void {
  flushPendingApply()
  const duration = typeof document === 'undefined' ? 0 : motionMs('--motion-density')
  if (!duration) {
    apply()
    return
  }
  const root = document.documentElement
  const app = document.getElementById('app')
  if (!app || typeof app.animate !== 'function') {
    apply()
    return
  }
  const half = duration / 2
  const easing = getComputedStyle(root).getPropertyValue('--motion-ease').trim() || 'ease'
  const fadeOut = app.animate([{ opacity: 1 }, { opacity: 0.35 }], { duration: half, easing, fill: 'forwards' })
  pendingApply = () => {
    apply()
    void nextTick(() => {
      app.animate([{ opacity: 0.35 }, { opacity: 1 }], { duration: half, easing })
      fadeOut.cancel()
    })
  }
  fallbackTimer = setTimeout(flushPendingApply, half)
}

export function resetDensityForTests(): void {
  flushPendingApply()
  density.value = DESIGN_SYSTEM_DEFAULT_DENSITY
  applyDensityToDom(DESIGN_SYSTEM_DEFAULT_DENSITY)
}

export function useDensity() {
  applyDensityToDom(density.value)

  function setDensity(mode: DensityMode): void {
    swapDensity(() => {
      density.value = mode
      applyDensityToDom(mode)
    })
    try {
      if (typeof localStorage !== 'undefined') {
        localStorage.setItem(DENSITY_STORAGE_KEY, mode)
      }
    } catch {
      /* storage unavailable: density still applies for this session */
    }
    void saveSetting(DENSITY_STORAGE_KEY, mode).catch((err) => {
      console.debug('[useDensity] Error saving density to backend:', err)
    })
  }

  function toggleDensity(): void {
    setDensity(density.value === 'compact' ? 'cozy' : 'compact')
  }

  return {
    density,
    setDensity,
    toggleDensity,
    syncFromBackend,
  }
}

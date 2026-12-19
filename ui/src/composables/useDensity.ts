import { ref } from 'vue'
import { invokeCommand } from '@/api/tauri'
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

async function syncFromBackend(): Promise<void> {
  try {
    const res = await invokeCommand<Record<string, string>>('get_kv_settings', {
      keys: [DENSITY_STORAGE_KEY],
    })
    const backendValue = res && typeof res === 'object' ? res[DENSITY_STORAGE_KEY] : undefined
    if (isDensityMode(backendValue) && backendValue !== density.value) {
      density.value = backendValue
      applyDensityToDom(backendValue)
      try {
        if (typeof localStorage !== 'undefined') {
          localStorage.setItem(DENSITY_STORAGE_KEY, backendValue)
        }
      } catch {
        /* localStorage unavailable */
      }
    }
  } catch (err) {
    console.debug('[useDensity] Could not sync density from backend:', err)
  }
}

if (typeof window !== 'undefined') {
  queueMicrotask(() => {
    void syncFromBackend()
  })
}

export function resetDensityForTests(): void {
  density.value = DESIGN_SYSTEM_DEFAULT_DENSITY
  applyDensityToDom(DESIGN_SYSTEM_DEFAULT_DENSITY)
}

export function useDensity() {
  applyDensityToDom(density.value)

  function setDensity(mode: DensityMode): void {
    density.value = mode
    applyDensityToDom(mode)
    try {
      if (typeof localStorage !== 'undefined') {
        localStorage.setItem(DENSITY_STORAGE_KEY, mode)
      }
    } catch {
      /* storage unavailable: density still applies for this session */
    }
    void invokeCommand('save_setting', { key: DENSITY_STORAGE_KEY, value: mode }).catch((err) => {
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

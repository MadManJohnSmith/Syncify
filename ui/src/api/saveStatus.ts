/**
 * Estado de guardado de Ajustes (#782).
 *
 * Ajustes se guarda solo, así que un único indicador cuenta lo que pasa:
 * guardando, guardado o error. Las escrituras de `api/` pasan por
 * `trackSave`, de modo que ninguna pestaña tiene que informar por su cuenta.
 */
import { formatActionError } from '@/composables/useActionError'
import { computed, readonly, ref } from 'vue'

export type SaveStatus = 'idle' | 'saving' | 'saved' | 'restored' | 'error'

const RESTORED_BADGE_MS = 5000

const pending = ref(0)
const failure = ref<string | null>(null)
const savedOnce = ref(false)
const restored = ref(false)
let restoredTimer: ReturnType<typeof setTimeout> | null = null

function clearRestored(): void {
    if (restoredTimer !== null) {
        clearTimeout(restoredTimer)
        restoredTimer = null
    }
    restored.value = false
}

const status = computed<SaveStatus>(() => {
    if (pending.value > 0) return 'saving'
    if (failure.value !== null) return 'error'
    if (restored.value) return 'restored'
    return savedOnce.value ? 'saved' : 'idle'
})

function messageOf(error: unknown): string {
    return formatActionError(error)
}

/** Un valor rechazado antes de guardar, o un fallo que no pasó por `trackSave`. */
export function reportSaveError(message: string): void {
    clearRestored()
    failure.value = message
}

/** Muestra brevemente el estado "Defaults restored" tras un reset completo. */
export function markDefaultsRestored(): void {
    clearRestored()
    failure.value = null
    savedOnce.value = false
    restored.value = true
    restoredTimer = setTimeout(() => {
        restoredTimer = null
        restored.value = false
    }, RESTORED_BADGE_MS)
}

/** Registra una escritura. El fallo queda visible y se relanza. */
export async function trackSave<T>(write: Promise<T>): Promise<T> {
    clearRestored()
    // Una tanda nueva borra el error de la anterior.
    if (pending.value === 0) failure.value = null
    pending.value += 1
    try {
        const result = await write
        savedOnce.value = true
        return result
    } catch (error) {
        failure.value = messageOf(error)
        throw error
    } finally {
        pending.value -= 1
    }
}

export function resetSaveStatus(): void {
    clearRestored()
    failure.value = null
    savedOnce.value = false
}

export function useSaveStatus() {
    return { status, error: readonly(failure) }
}

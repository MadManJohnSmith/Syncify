/**
 * Estado de guardado de Ajustes (#782).
 *
 * Ajustes se guarda solo, así que un único indicador cuenta lo que pasa:
 * guardando, guardado o error. Las escrituras de `api/` pasan por
 * `trackSave`, de modo que ninguna pestaña tiene que informar por su cuenta.
 */
import { formatActionError } from '@/composables/useActionError'
import { computed, readonly, ref } from 'vue'

export type SaveStatus = 'idle' | 'saving' | 'saved' | 'error'

const pending = ref(0)
const failure = ref<string | null>(null)
const savedOnce = ref(false)

const status = computed<SaveStatus>(() => {
    if (pending.value > 0) return 'saving'
    if (failure.value !== null) return 'error'
    return savedOnce.value ? 'saved' : 'idle'
})

function messageOf(error: unknown): string {
    return formatActionError(error)
}

/** Un valor rechazado antes de guardar, o un fallo que no pasó por `trackSave`. */
export function reportSaveError(message: string): void {
    failure.value = message
}

/** Registra una escritura. El fallo queda visible y se relanza. */
export async function trackSave<T>(write: Promise<T>): Promise<T> {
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
    failure.value = null
    savedOnce.value = false
}

export function useSaveStatus() {
    return { status, error: readonly(failure) }
}

/**
 * #602: recuerda el scrollTop de un contenedor propio por ruta y lo repone al
 * volver. Las listas de álbumes y artistas no están en el KeepAlive acotado
 * (su estado de filtros vive en la URL y se remontan al volver del detalle),
 * así que el navegador no tiene dónde restaurar un scroller que no es el de
 * la ventana.
 *
 * La memoria es de sesión (módulo), no persistente: un reinicio abre las
 * listas arriba. La clave identifica la lista y la consulta efectiva; se
 * guarda al desmontar, cuando la ruta ya es la del detalle, así que no puede
 * leerse de `route` en ese momento.
 *
 * #610: la primera página puede ser más corta que la posición guardada. En
 * ese caso el navegador recorta `scrollTop` y la vista llama a `reapply()`
 * cuando llegan más filas. Un scroll del usuario cancela la repetición.
 */
import { onBeforeUnmount, toValue, watch } from 'vue'
import type { MaybeRefOrGetter, Ref } from 'vue'

const positions = new Map<string, number>()

export function useScrollMemory(
    containerRef: Ref<HTMLElement | null>,
    key: MaybeRefOrGetter<string>
) {
    let pending: number | null = null
    let applied: number | null = null
    let listening: HTMLElement | null = null

    function applyPending(): void {
        const el = containerRef.value
        if (!el || pending === null) return
        el.scrollTop = pending
        applied = el.scrollTop
        if (el.scrollTop >= pending - 1) {
            pending = null
        }
        el.dispatchEvent(new Event('scroll'))
    }

    function cancelOnUserScroll(): void {
        const el = containerRef.value
        if (!el || pending === null) return
        // `restore()` escribe `applied` antes de despachar su propio evento;
        // cualquier otra posición es el usuario tomando el control.
        if (el.scrollTop !== applied) {
            pending = null
        }
    }

    // El contenedor aparece cuando termina la carga inicial (el template usa
    // v-if), así que el listener se engancha cuando la ref cambia, no en
    // `onMounted`.
    watch(
        containerRef,
        (el, previous) => {
            if (previous) {
                previous.removeEventListener('scroll', cancelOnUserScroll)
            }
            listening = el
            if (el) {
                el.addEventListener('scroll', cancelOnUserScroll, { passive: true })
            }
        },
        { flush: 'sync' }
    )

    // Cambiar de consulta invalida la restauración pendiente: la posición
    // guardada pertenece a otra lista y no debe arrastrar la nueva.
    watch(
        () => toValue(key),
        () => {
            pending = null
            applied = null
        }
    )

    onBeforeUnmount(() => {
        if (listening) {
            listening.removeEventListener('scroll', cancelOnUserScroll)
            listening = null
        }
        const el = containerRef.value
        if (!el) return
        const top = pending ?? el.scrollTop
        const currentKey = toValue(key)
        if (top > 0) {
            positions.set(currentKey, top)
        } else {
            positions.delete(currentKey)
        }
    })

    /** Repone la posición y deja que el handler de scroll realinee la ventana. */
    function restore(): void {
        const el = containerRef.value
        const top = positions.get(toValue(key))
        if (!el || !top) return
        pending = top
        applyPending()
    }

    /** Reaplica la posición pendiente cuando la lista crece con más filas. */
    function reapply(): void {
        applyPending()
    }

    return { restore, reapply }
}

/** Solo para tests: deja la memoria sin entradas entre casos. */
export function resetScrollMemoryForTests(): void {
    positions.clear()
}

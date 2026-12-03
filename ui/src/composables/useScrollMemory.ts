/**
 * #602: recuerda el scrollTop de un contenedor propio por ruta y lo repone al
 * volver. Las listas de álbumes y artistas no están en el KeepAlive acotado
 * (su estado de filtros vive en la URL y se remontan al volver del detalle),
 * así que el navegador no tiene dónde restaurar un scroller que no es el de
 * la ventana.
 *
 * La memoria es de sesión (módulo), no persistente: un reinicio abre las
 * listas arriba. La clave identifica la lista; se guarda al desmontar, cuando
 * la ruta ya es la del detalle, así que no puede leerse de `route` en ese
 * momento.
 */
import { onBeforeUnmount } from 'vue'
import type { Ref } from 'vue'

const positions = new Map<string, number>()

export function useScrollMemory(
    containerRef: Ref<HTMLElement | null>,
    key: string
) {
    onBeforeUnmount(() => {
        const el = containerRef.value
        if (!el) return
        if (el.scrollTop > 0) {
            positions.set(key, el.scrollTop)
        } else {
            positions.delete(key)
        }
    })

    /** Repone la posición y deja que el handler de scroll realinee la ventana. */
    function restore(): void {
        const el = containerRef.value
        const top = positions.get(key)
        if (!el || !top) return
        el.scrollTop = top
        el.dispatchEvent(new Event('scroll'))
    }

    return { restore }
}

/** Solo para tests: deja la memoria sin entradas entre casos. */
export function resetScrollMemoryForTests(): void {
    positions.clear()
}

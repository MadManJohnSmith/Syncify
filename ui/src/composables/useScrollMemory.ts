/**
 * #602: recuerda el scrollTop de un contenedor propio por ruta y lo repone al
 * volver. Las listas de álbumes y artistas no están en el KeepAlive acotado
 * (su estado de filtros vive en la URL y se remontan al volver del detalle),
 * así que el navegador no tiene dónde restaurar un scroller que no es el de
 * la ventana.
 *
 * La memoria es de sesión (módulo), no persistente: un reinicio abre las
 * listas arriba. La clave identifica la lista y la consulta efectiva; se
 * anota en cada scroll y al desmontar o desactivar, cuando la ruta ya es la
 * del detalle, así que no puede leerse de `route` en ese momento.
 *
 * #610: la primera página puede ser más corta que la posición guardada. En
 * ese caso el navegador recorta `scrollTop` y la vista llama a `reapply()`
 * cuando llegan más filas. Un scroll del usuario cancela la repetición.
 */
import { onActivated, onBeforeUnmount, onDeactivated, toValue, watch } from 'vue'
import type { MaybeRefOrGetter, Ref } from 'vue'

const positions = new Map<string, number>()

export function useScrollMemory(
    containerRef: Ref<HTMLElement | null>,
    key: MaybeRefOrGetter<string>
) {
    let pending: number | null = null
    let applied: number | null = null
    let listening: HTMLElement | null = null
    // X-37: las vistas en KeepAlive se desactivan, no se desmontan, y el nodo
    // separado del documento mide scrollTop 0: la posición se anota al vuelo.
    let active = true
    let wasDeactivated = false

    function applyPending(): void {
        const el = containerRef.value
        if (!el || pending === null || !active) return
        el.scrollTop = pending
        applied = el.scrollTop
        if (el.scrollTop >= pending - 1) {
            pending = null
        }
        el.dispatchEvent(new Event('scroll'))
    }

    function remember(top: number): void {
        const currentKey = toValue(key)
        if (top > 0) {
            positions.set(currentKey, top)
        } else {
            positions.delete(currentKey)
        }
    }

    function onScroll(): void {
        const el = containerRef.value
        if (!el || !active) return
        if (pending !== null) {
            // `restore()` escribe `applied` antes de despachar su propio evento;
            // cualquier otra posición es el usuario tomando el control.
            if (el.scrollTop === applied) return
            pending = null
        }
        remember(el.scrollTop)
    }

    // El contenedor aparece cuando termina la carga inicial (el template usa
    // v-if), así que el listener se engancha cuando la ref cambia, no en
    // `onMounted`.
    watch(
        containerRef,
        (el, previous) => {
            if (previous) {
                previous.removeEventListener('scroll', onScroll)
            }
            listening = el
            if (el) {
                el.addEventListener('scroll', onScroll, { passive: true })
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
            listening.removeEventListener('scroll', onScroll)
            listening = null
        }
        // Ya desactivada, el nodo mide 0: vale lo anotado mientras se veía.
        const el = containerRef.value
        if (!el || !active) return
        remember(pending ?? el.scrollTop)
    })

    onDeactivated(() => {
        const el = containerRef.value
        if (el && (pending ?? el.scrollTop) > 0) remember(pending ?? el.scrollTop)
        active = false
        wasDeactivated = true
    })

    onActivated(() => {
        active = true
    })

    /** Repone la posición y deja que el handler de scroll realinee la ventana. */
    function restore(): void {
        const el = containerRef.value
        const top = positions.get(toValue(key))
        if (!el) return
        if (!top) {
            // La ventana virtual puede conservar el desplazamiento viejo.
            if (wasDeactivated) el.dispatchEvent(new Event('scroll'))
            return
        }
        pending = top
        applyPending()
    }

    /** Reaplica la posición pendiente cuando la lista crece con más filas. */
    function reapply(): void {
        applyPending()
    }

    /**
     * The list went back to the top on purpose (new query): a scroller already
     * at 0 fires no scroll event, so the old position is dropped here.
     */
    function forget(): void {
        positions.delete(toValue(key))
        pending = null
    }

    return { restore, reapply, forget }
}

/** Solo para tests: deja la memoria sin entradas entre casos. */
export function resetScrollMemoryForTests(): void {
    positions.clear()
}

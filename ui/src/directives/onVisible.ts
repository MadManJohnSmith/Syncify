import type { Directive } from 'vue'

/**
 * `v-on-visible="(visible) => …"`: avisa cuando el elemento entra o sale del
 * viewport (con 200 px de margen). Sirve para pedir datos solo de las filas que
 * se ven. Sin IntersectionObserver (tests, motores antiguos) se considera
 * visible al montar: el comportamiento anterior, todo cargado.
 */
type VisibilityHandler = (visible: boolean) => void

const handlers = new WeakMap<Element, VisibilityHandler>()
let observer: IntersectionObserver | null = null

function sharedObserver(): IntersectionObserver | null {
  if (typeof IntersectionObserver === 'undefined') return null
  observer ??= new IntersectionObserver(
    (entries) => {
      for (const entry of entries) handlers.get(entry.target)?.(entry.isIntersecting)
    },
    { rootMargin: '200px' },
  )
  return observer
}

export const vOnVisible: Directive<Element, VisibilityHandler> = {
  mounted(el, binding) {
    handlers.set(el, binding.value)
    const io = sharedObserver()
    if (io) io.observe(el)
    else binding.value(true)
  },
  updated(el, binding) {
    handlers.set(el, binding.value)
  },
  beforeUnmount(el) {
    handlers.get(el)?.(false)
    handlers.delete(el)
    observer?.unobserve(el)
  },
}

/** Solo para tests: el observador compartido sobrevive entre montajes. */
export function resetOnVisibleObserverForTests(): void {
  observer?.disconnect()
  observer = null
}

import { onActivated } from 'vue'

/**
 * Vuelve a leer cuando una vista retenida por KeepAlive (keepAliveViews.ts)
 * se muestra otra vez. onMounted solo corre una vez en esas vistas, así que lo
 * que cambió mientras estaban ocultas (una cuenta conectada en Accounts, un
 * job terminado) no llegaba nunca.
 *
 * La primera activación sigue al montaje, que ya leyó: se omite. Llamarlo en
 * setup, también desde un hijo de la vista retenida (la activación se propaga).
 */
export function useRefreshOnReactivate(refresh: () => unknown): void {
  let first = true
  onActivated(() => {
    if (first) {
      first = false
      return
    }
    void refresh()
  })
}
